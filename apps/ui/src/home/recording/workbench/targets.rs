//! Keep the first row and the current target visible. Use the shared floating
//! picker for longer lists, without moving the sound and output controls.
use super::*;
use platform_win::locale::pick;

const ALL: &str = "record-targets-all";
const HEIGHT: f32 = 108.;

fn window_meta(item: &host_recording::WindowInfo) -> String {
    let mut meta = format!("{} × {}", item.width, item.height);
    if !item.app.is_empty() && item.app != item.title {
        meta.push_str(&format!(" · {}", item.app));
    }
    meta
}

fn display_meta(item: &host_recording::MonitorInfo) -> String {
    format!(
        "{} × {}  ·  {}%",
        item.width, item.height, item.scale_percent
    )
}

impl Page {
    pub(in crate::home::recording) fn close_target_picker(&self) {
        if self.picker.expanded(ALL) {
            self.picker.close();
        }
    }

    fn all_targets(
        &self,
        windows: bool,
        count: usize,
        selected: Option<usize>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let caption = if windows {
            platform_win::tr_format!(
                "全部窗口 ({count})",
                "All windows ({count})",
                "全部視窗 ({count})"
            )
        } else {
            platform_win::tr_format!(
                "全部显示器 ({count})",
                "All displays ({count})",
                "全部顯示器 ({count})"
            )
        };
        self.picker
            .button(
                ALL,
                tr("录制目标").to_owned(),
                caption,
                158.,
                enabled,
                selected.map(|i| i.to_string()),
                || {
                    (0..count)
                        .map(|i| {
                            let label = if windows {
                                let item = &self.windows[i];
                                format!("{} · {}", item.title, window_meta(item))
                            } else {
                                let item = &self.monitors[i];
                                format!("{} · {}", display_name(i, item), display_meta(item))
                            };
                            (Some(i.to_string()), label)
                        })
                        .collect()
                },
                move |this, key, _, cx| {
                    let Some(index) = key.and_then(|v| v.parse::<usize>().ok()) else {
                        return;
                    };
                    if this.status_sync.refresh_targets || this.status.active() {
                        return;
                    }
                    if windows && this.mode == "window" && this.window_task.is_none() {
                        this.select_window(index, cx);
                    } else if !windows && this.mode == "display" {
                        this.select_display(index, cx);
                    }
                },
                cx,
            )
            .debug_selector(|| ALL.into())
    }

    pub(in crate::home::recording) fn target_cards(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = self.spot("录制目标", toolbar::group().py(px(14.)).gap(px(10.)));
        let windows = self.mode == "window";
        let pending = self.mode != "region"
            && ((self.status_sync.refresh_targets
                && !self.status.active()
                && !self.status_sync.timed_out())
                || (windows && self.window_task.is_some()));
        let waiting = self.target_wait.visible(pending, cx);
        let cols = (((width - 36.) / 218.) as usize).clamp(1, 4);
        let (count, selected) = if windows {
            (
                self.windows.len(),
                self.windows
                    .iter()
                    .position(|i| i.handle == self.selected_window),
            )
        } else {
            (
                self.monitors.len(),
                self.monitors.iter().position(|i| i.id == self.selected),
            )
        };
        let enabled = !pending && !self.status_sync.refresh_targets && !self.status.active();
        if self.mode == "region" || !enabled || count <= cols {
            self.close_target_picker();
        }
        if self.mode == "region" {
            return panel.child(note(
                "点击「开始区域录制」后拖出选区，再点截图工具栏的「区域录制」。",
            ));
        }
        let missing = !windows && count > 0 && selected.is_none() && enabled;
        let hint = if waiting {
            tr(if windows {
                "正在读取窗口…"
            } else {
                "正在读取…"
            })
        } else if missing {
            tr("请重新选择显示器")
        } else if windows {
            pick(
                "选择要录制的窗口。",
                "Choose a window to record.",
                "選擇要錄製的視窗。",
            )
        } else {
            tr("选择要录制的显示器。")
        };
        let retry = (self.window_error.is_some() && windows) || self.status_sync.timed_out();
        let refresh = !pending && !self.status.active();
        let panel = panel.child(
            row()
                .child(
                    note(hint.to_owned())
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .when(missing, |d| d.text_color(rgb(0xb56a00))),
                )
                .when(count > cols, |d| {
                    d.child(self.all_targets(windows, count, selected, enabled, cx))
                })
                .child(
                    action_button(
                        "refresh-targets",
                        tr(if retry { "重试" } else { "刷新" }).into(),
                        false,
                        refresh,
                    )
                    .w(px(84.))
                    .flex_none()
                    .when(refresh, |d| {
                        d.tab_index(0).on_click(cx.listener(move |this, _, _, cx| {
                            if windows && !this.status_sync.timed_out() {
                                this.refresh_windows(cx)
                            } else {
                                this.refresh_monitors(cx)
                            }
                        }))
                    }),
                ),
        );
        if count == 0 {
            let message = if pending {
                None
            } else if self.status.active() {
                Some(tr("正在录制，请先点击停止"))
            } else if self.status_sync.timed_out() {
                Some(tr("录制状态不可用"))
            } else if windows {
                Some(tr(self.window_error.unwrap_or("没有可录制的窗口")))
            } else {
                Some(tr("显示器列表暂不可用"))
            };
            return panel.child(
                div()
                    .h(px(HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(message, |v, s| {
                        v.child(
                            note(s.to_owned()).when(windows && self.window_error.is_some(), |d| {
                                d.text_color(rgb(0xb42318))
                            }),
                        )
                    }),
            );
        }

        // Do not move the earlier cards when the user chooses an off-row item.
        let mut cards = grid(width - 36., 218., 4).h(px(HEIGHT));
        for slot in 0..count.min(cols) {
            let index = selected
                .filter(|&i| slot + 1 == cols && i >= cols)
                .unwrap_or(slot);
            let active = Some(index) == selected;
            let (id, name, meta, primary) = if windows {
                let item = &self.windows[index];
                (
                    "record-window",
                    item.title.clone(),
                    window_meta(item),
                    false,
                )
            } else {
                let item = &self.monitors[index];
                (
                    "record-display",
                    display_name(index, item),
                    display_meta(item),
                    item.primary,
                )
            };
            cards = cards.child(
                card(id, index, name.clone(), active, enabled)
                    .debug_selector(move || format!("{id}-{index}"))
                    .child(strong(name))
                    .child(
                        note(meta)
                            .truncate()
                            .when(active, |d| d.text_color(selected_text())),
                    )
                    .child(
                        row()
                            .when(primary, |d| d.child(badge("主屏")))
                            .when(active, |d| d.child(badge("已选中"))),
                    )
                    .when(enabled, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if windows {
                                this.select_window(index, cx);
                            } else {
                                this.select_display(index, cx);
                            }
                        }))
                    }),
            );
        }
        panel.child(cards)
    }
}

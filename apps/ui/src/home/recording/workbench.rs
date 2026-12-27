//! 录制来源选择和项目卡片。以窗口可用宽度决定列数。
use super::*;
use highlighter_host::usage::time::{TimeZone, format_local_datetime};
use library::Transfer;

const ALL_PAGE_SIZE: usize = 12;

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}
fn grid(width: f32, min: f32, max: u16) -> Div {
    div()
        .grid()
        .grid_cols(((width / min) as u16).clamp(1, max))
        .gap(px(10.))
        .w_full()
}
fn strong(text: String) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(14.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
}
fn card(id: &'static str, index: usize, name: String, selected: bool) -> Stateful<Div> {
    let t = general::colors();
    div()
        .id((id, index))
        .role(Role::Button)
        .tab_index(0)
        .aria_selected(selected)
        .aria_label(name)
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(12.))
        .cursor_pointer()
        .rounded(general::radius())
        .border_1()
        .border_color(rgb(0xd7e1ec))
        .bg(rgb(0xffffff))
        .when(selected, |d| {
            d.bg(gpui::rgb(t.selected)).text_color(selected_text()).border_color(field_focus_color())
        })
        .hover(|v| v.border_color(field_focus_color()))
        .focus_visible(move |v| v.border_color(gpui::rgb(if selected { t.selected_ink } else { t.ink })))
}
fn badge(label: &'static str) -> Div {
    note(label)
        .flex_none()
        .rounded(general::edge(6.))
        .px(px(6.))
        .py(px(2.))
        .bg(gpui::rgb(general::colors().selected))
        .text_color(selected_text())
}
fn display_name(index: usize, display: &host_recording::MonitorInfo) -> String {
    if display.name.is_empty() {
        format!("{} {}", tr("显示器"), index + 1)
    } else {
        format!("{} · {}", index + 1, display.name)
    }
}
impl Page {
    pub(super) fn source_summary(&self) -> String {
        if let Some(player) = &self.player {
            return player.name.clone();
        }
        let target = match self.mode.as_str() {
            "region" => tr("区域录制").to_owned(),
            "window" => self
                .windows
                .iter()
                .find(|item| item.handle == self.selected_window)
                .map(|item| item.title.clone())
                .unwrap_or_else(|| tr("请先选择要录制的窗口").to_owned()),
            _ => self
                .monitors
                .iter()
                .enumerate()
                .find(|(_, item)| item.id == self.selected)
                .map(|(i, item)| display_name(i, item))
                .unwrap_or_else(|| tr("请重新选择显示器").to_owned()),
        };
        let mut sources = vec![target];
        if self.settings.audio_system {
            sources.push(tr(if self.application_audio() { "应用声音" } else { "系统声音" }).to_owned());
        }
        if self.settings.audio_microphone {
            let id = &self.settings.audio_microphone_device_id;
            let name = self
                .microphones
                .iter()
                .find(|item| &item.id == id)
                .map(|item| item.name.as_str())
                .unwrap_or_else(|| {
                    tr(if id.is_empty() {
                        "默认输入设备"
                    } else {
                        "已选设备不可用"
                    })
                });
            sources.push(format!("{} · {name}", tr("麦克风")));
        }
        if sources.len() == 1 {
            sources.push(tr("无声").to_owned());
        }
        sources.join("  ·  ")
    }

    pub(super) fn mode_cards(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut cards = div().grid().grid_cols(if width >= 552. { 3 } else { 1 })
            .gap(px(10.)).w_full();
        for (index, (mode, glyph, label, hint)) in [
            ("region", "\u{e8c8}", "区域录制", "框选屏幕的一部分"),
            ("display", "\u{e7f4}", "全屏录制", "录制一台显示器"),
            ("window", "\u{e8a7}", "窗口录制", "跟随指定窗口"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.mode == mode;
            cards = cards.child(
                search::mark(self.hit.as_ref(), &[label], card("record-mode", index, tr(label).to_owned(), active))
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .debug_selector(|| format!("record-mode-{index}"))
                    .child(icon(glyph).text_size(px(21.)).when(active, |d| d.text_color(selected_text())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(strong(tr(label).to_owned()))
                            .child(note(hint).when(active, |d| d.text_color(selected_text()))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_mode(mode, cx))),
            );
        }
        cards
    }

    pub(super) fn target_cards(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let panel = self.spot("录制目标", toolbar::group().py(px(14.)).gap(px(10.)));
        if self.mode == "region" {
            return panel.child(note(
                "点击「开始区域录制」后拖出选区，再点截图工具栏的「区域录制」。",
            ));
        }
        let windows = self.mode == "window";
        let hint = if windows {
            "选择一个窗口，列表变化时可手动刷新。"
        } else {
            "选择要录制的显示器。"
        };
        let button = if self.window_error.is_some() && windows {
            "重试"
        } else {
            "刷新"
        };
        let panel = panel.child(
            row().child(note(hint).flex_1()).child(
                control("refresh-targets", button, false)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if windows {
                            this.refresh_windows(cx)
                        } else {
                            this.refresh_monitors(cx)
                        }
                    })),
            ),
        );
        let mut cards = grid(width - 36., 218., 4);
        if windows {
            if self.window_task.is_some() {
                return panel.child(note("正在读取窗口…"));
            }
            if let Some(error) = self.window_error {
                return panel.child(note(error).text_color(rgb(0xb42318)));
            }
            if self.windows.is_empty() {
                return panel.child(note("没有可录制的窗口"));
            }
            for (index, item) in self.windows.iter().enumerate() {
                let selected = item.handle == self.selected_window;
                let mut meta = format!("{} × {}", item.width, item.height);
                if !item.app.is_empty() && item.app != item.title {
                    meta.push_str(&format!(" · {}", item.app));
                }
                cards = cards.child(
                    card("record-window", index, item.title.clone(), selected)
                        .child(strong(item.title.clone()))
                        .child(note(meta).truncate().when(selected, |d| d.text_color(selected_text())))
                        .when(selected, |card| card.child(row().child(badge("已选中"))))
                        .on_click(cx.listener(move |this, _, _, cx| this.select_window(index, cx))),
                );
            }
            panel.child(cards)
        } else {
            if self.monitors.is_empty() {
                return panel.child(note("显示器列表暂不可用"));
            }
            for (index, item) in self.monitors.iter().enumerate() {
                let selected = item.id == self.selected;
                let name = display_name(index, item);
                cards = cards.child(
                    card("record-display", index, name.clone(), selected)
                        .child(strong(name))
                        .child(note(format!(
                            "{} × {}  ·  {}%",
                            item.width, item.height, item.scale_percent
                        )).when(selected, |d| d.text_color(selected_text())))
                        .child(
                            row()
                                .when(item.primary, |line| line.child(badge("主屏")))
                                .when(selected, |line| line.child(badge("已选中"))),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select_display(index, cx)),
                        ),
                );
            }
            panel
                .when(
                    !self.monitors.iter().any(|item| item.id == self.selected),
                    |panel| panel.child(note("请重新选择显示器").text_color(rgb(0xb56a00))),
                )
                .child(cards)
        }
    }

    pub(super) fn storage_card(&self, cx: &mut Context<Self>) -> Div {
        self.spot("保存位置", toolbar::group().py(px(14.)).gap(px(10.)))
            .child(row().child(badge("MP4")).child(note(
                host_recording::output_dir(&self.settings)
                    .to_string_lossy()
                    .into_owned(),
            )))
            .child(
                row()
                    .child(
                        search::mark(self.hit.as_ref(), &["选择录制保存目录"], action_button(
                            "record-choose-dir", tr("选择录制保存目录").into(), false, !self.picking_directory,
                        )).when(!self.picking_directory, |button| {
                            button.on_click(cx.listener(|this, _, w, cx| this.choose_save_directory(w, cx)))
                        }),
                    )
                    .child(
                        search::mark(self.hit.as_ref(), &["打开保存目录"], control("record-open-dir", "打开保存目录", false))
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.open_directory(cx))),
                    )
                    .when(!self.settings.save_directory.trim().is_empty(), |row| {
                        row.child(
                            search::mark(self.hit.as_ref(), &["恢复默认目录"], control("record-reset-dir", "恢复默认目录", false))
                                .tab_index(0)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.reset_save_directory(cx)),
                                ),
                        )
                    }),
            )
    }

    fn change_history(
        &mut self,
        all: bool,
        mode: &'static str,
        page: usize,
        cx: &mut Context<Self>,
    ) {
        if (self.history_all, self.history_filter, self.history_page) != (all, mode, page) {
            self.history_changed.start(cx);
        }
        self.history_all = all;
        self.history_filter = mode;
        self.history_page = page;
        self.confirm_delete = None;
        self.library.confirm = None;
        self.rename = None;
        cx.notify();
    }

    pub(super) fn show_removed(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.projects.iter().position(|p| p.removed) {
            self.change_history(true, "", index / ALL_PAGE_SIZE, cx);
        }
    }

    pub(super) fn history_cards(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let all = self.history_all;
        let filter = self.history_filter;
        let mut scope = segments();
        for (i, (selected, label)) in [(false, "最近"), (true, "全部")].into_iter().enumerate()
        {
            scope = scope.child(
                segment(("rec-scope", i), tr(label), all == selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_history(selected, filter, 0, cx)
                    })),
            );
        }
        let mut bar = row().child(scope).child(div().flex_1());
        let modes = [
            ("", "全部类型"),
            ("display", "全屏录制"),
            ("region", "区域录制"),
            ("window", "窗口录制"),
        ];
        let current = modes.iter().position(|&(mode, _)| mode == filter).unwrap_or(0);
        bar = bar.child(
            self.picker.setting(
                "rec-filter",
                "录制类型",
                modes.map(|(_, label)| label),
                current,
                platform_win::locale::pick(132., 184., 132.),
                true,
                cx,
                move |this, i, _, cx| this.change_history(this.history_all, modes[i].0, 0, cx),
            ).debug_selector(|| "rec-filter".into()),
        );
        bar = bar.child(
            control("rec-reload", "刷新", false)
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_projects(cx))),
        );
        let panel = self
            .spot("录制项目", toolbar::group().py(px(14.)).gap(px(12.)))
            .child(bar);
        let panel = self.library_controls(panel, cx);
        let indices: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| (all || !p.removed) && (filter.is_empty() || p.mode == filter))
            .map(|(i, _)| i)
            .collect();
        let pending = self.project_refresh_task.is_some() && indices.is_empty();
        let waiting = self.history_wait.visible(pending, cx);
        if indices.is_empty() {
            return panel.child(note(if pending {
                "正在读取录制历史…"
            } else {
                "尚无录制项目"
            }).when(pending && !waiting, |v| v.opacity(0.)));
        }
        let limit = if all { ALL_PAGE_SIZE } else { 6 };
        let last = if all { (indices.len() - 1) / limit } else { 0 };
        let page = self.history_page.min(last);
        let current = &indices[page * limit..((page + 1) * limit).min(indices.len())];
        self.ensure_project_thumbnails(current, cx);
        let mut cards = grid(width - 36., 276., 3);
        for (position, &i) in current.iter().enumerate() {
            let card = self.project_card(i, cx);
            cards = cards.child(if position < 8 {
                self.history_changed.row(card, field_focus_color(), 100.)
            } else { card });
        }
        panel.child(cards).when(last > 0, |panel| {
            panel.child(
                row()
                    .justify_center()
                    .when(page > 0, |row| {
                        row.child(
                            control("history-prev", "上一页", false)
                                .tab_index(0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.change_history(true, filter, page - 1, cx)
                                })),
                        )
                    })
                    .child(note(format!("{} / {}", page + 1, last + 1)))
                    .when(page < last, |row| {
                        row.child(
                            control("history-next", "下一页", false)
                                .tab_index(0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.change_history(true, filter, page + 1, cx)
                                })),
                        )
                    }),
            )
        })
    }

    fn project_card(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let p = &self.projects[index];
        let key = format!("{}:{}", p.id, p.path);
        let thumb = self.project_thumbnails.get(&key).cloned().flatten();
        let preview = div()
            .h(px(118.))
            .w_full()
            .bg(rgb(0x101820))
            .rounded(general::edge(6.))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        let preview = if let Some(image) = thumb {
            preview.child(
                gpui::img(image)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            )
        } else {
            preview.child(icon("\u{e714}").text_size(px(22.)))
        };
        let status = if p.missing {
            "文件缺失"
        } else if p.removed {
            "已移除记录（文件保留）"
        } else {
            project_status_label(&p.status)
        };
        let mut meta = vec![];
        if p.width > 0 {
            meta.push(format!("{} × {}", p.width, p.height));
        }
        if p.duration_ms > 0 {
            meta.push(duration_ms_text(p.duration_ms));
        }
        if p.bytes > 0 {
            meta.push(size_text(p.bytes));
        }
        let mut info = vec![format_local_datetime(
            (p.created_at / 1000) as i64,
            TimeZone::Local,
        )];
        if p.status != "legacy" || !p.tracks.is_empty() {
            info.push(project_tracks_text(&p.tracks));
        }
        if p.edit_count() > 0 {
            info.push(platform_win::tr_format!(
                "{n} 条编辑记录",
                "{n} edit(s)",
                "{n} 筆編輯記錄",
                n = p.edit_count()
            ));
        }
        let panel = toolbar::group()
            .px(px(10.))
            .py(px(10.))
            .min_w_0()
            .gap(px(6.))
            .child(preview)
            .child(row().child(badge(status)).when(!p.mode.is_empty(), |r| {
                r.child(note(project_mode_label(&p.mode)))
            }))
            .child(strong(p.name.clone()))
            .child(note(meta.join(" · ")))
            .child(note(info.join(" · ")))
            .when_some(audio::project_warning(p, true), |panel, warning| {
                panel.child(note(warning).text_color(rgb(0x9c580c)))
            })
            .when(!p.last_export.is_empty(), |panel| {
                let file = std::path::Path::new(&p.last_export)
                    .file_name()
                    .unwrap_or_default();
                panel.child(
                    note(format!("{} · {}", tr("已导出"), file.to_string_lossy())).truncate(),
                )
            })
            .child(div().flex_1());
        let panel = panel.when_some(self.jobs.deletion_error(p), |panel, error| {
            panel.child(note(error.clone()).text_color(rgb(0xb42318)))
        }).when_some(self.jobs.notes.get(&p.id), |panel, message| {
            panel.child(note(message.clone()).text_color(rgb(0xb42318)))
        });
        if self.probing(&p.id) {
            return panel.child(note("正在读取录制信息…"));
        }
        if self.library.running || self.jobs.busy(&p.id) {
            return panel.child(note("正在处理录制项目…"));
        }
        if p.removed && self.history_all
            && let Some(Transfer::Archive(target)) = &self.library.confirm
            && target.matches(p)
        {
            let target = target.clone();
            return panel
                .child(note("归档后，记录和编辑历史将移到独立文件，无法在此恢复。原片和分轨会保留。").text_color(rgb(0x9c580c)))
                .child(row()
                    .child(control(("archive-ok", index), "确认归档", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run_transfer(Transfer::Archive(target.clone()), cx)
                        })))
                    .child(control(("archive-no", index), "取消", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.library.confirm = None;
                            cx.notify();
                        }))));
        }
        if let Some((target, field)) = &self.rename
            && target.matches(p)
        {
            return panel.child(field.clone()).child(
                row()
                    .child(
                        control(("rename-ok", index), "保存", true)
                            .on_click(cx.listener(|this, _, _, cx| this.save_rename(cx))),
                    )
                    .child(
                        control(("rename-no", index), "取消", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.rename = None;
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        if self.confirm_delete.as_ref().is_some_and(|(target, _, _)| target.matches(p)) {
            return panel
                .child(note("将永久删除原片和分轨文件。").text_color(rgb(0xb42318)))
                .child(
                    row()
                        .child(
                            control(("delete-ok", index), "确认删除", false)
                                .tab_index(0)
                                .text_color(rgb(0xb42318))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_project(index, true, cx)
                                })),
                        )
                        .child(
                            control(("delete-no", index), "取消", false)
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_delete = None;
                                    cx.notify();
                                })),
                        ),
                );
        }
        let mut actions = row();
        if !p.missing && !p.removed {
            actions = actions
                .child(
                    control(("project-edit", index), "编辑", true)
                        .tab_index(0)
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.player_open(index, false, w, cx)),
                        ),
                )
                .child(
                    control(("project-play", index), "播放", false)
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.player_open(index, true, w, cx);
                        })),
                )
                .child(
                    control(("project-rename", index), "重命名", false)
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let Some(p) = this.projects.get(index) else {
                                return;
                            };
                            let field =
                                input::field(cx, w, "项目名称", "项目名称", 0, p.name.clone());
                            field.update(cx, |field, cx| {
                                field.compact = true;
                                field.focus_and_select_all(w, cx);
                            });
                            this.rename = Some((p.target(), field));
                            this.confirm_delete = None;
                            this.library.confirm = None;
                            cx.notify();
                        })),
                );
        }
        if !p.missing {
            actions = actions.child(
                control(("project-locate", index), "定位", false)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.reveal_project(index, cx))),
            );
        }
        let removed = p.removed;
        actions = actions.child(
            control(
                ("project-remove", index),
                if removed {
                    "恢复记录"
                } else {
                    "移除记录"
                },
                false,
            )
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_project_removed(index, !removed, cx)
            })),
        );
        if removed && self.history_all {
            let target = p.target();
            actions = actions.child(
                control(("project-archive", index), "归档记录", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_transfer(Transfer::Archive(target.clone()), cx)
                    })),
            );
        }
        if p.status != "legacy" && (!p.missing || !p.system_track.is_empty() || !p.microphone_track.is_empty()) {
            actions = actions.child(
                control(("project-delete", index), "删除素材", false)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_project(index, false, cx))),
            );
        }
        panel.child(actions)
    }
}

//! Project actions, preview and export inspector. Timeline edits live in timeline.rs.
use super::*;
use host_recording::{Clip, ExportOptions};
use timeline::stamp;

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap(px(6.))
}

#[derive(Clone, Copy)]
enum Setting {
    Format,
    Resolution,
    Quality,
    Fps,
    GifEdge,
    GifFps,
}
impl Setting {
    fn choices(
        self,
        o: &ExportOptions,
    ) -> (&'static str, &'static str, &'static [&'static str], usize) {
        match self {
            Self::Format => (
                "edit-fmt",
                "导出格式",
                &["MP4", "GIF", "WebM"],
                match o.format.as_str() {
                    "gif" => 1,
                    "webm" => 2,
                    _ => 0,
                },
            ),
            Self::Resolution => (
                "edit-size",
                "导出分辨率",
                &["原始尺寸", "1080p", "720p", "480p"],
                match o.edge {
                    1920 => 1,
                    1280 => 2,
                    854 => 3,
                    _ => 0,
                },
            ),
            Self::Quality => (
                "edit-quality",
                "导出质量",
                &["标准画质", "高质量", "极高画质"],
                o.quality,
            ),
            Self::Fps => (
                "edit-fps",
                "导出帧率",
                &["源帧率", "30 FPS", "60 FPS"],
                match o.fps {
                    30 => 1,
                    60 => 2,
                    _ => 0,
                },
            ),
            Self::GifEdge => (
                "gif-edge",
                "GIF 长边",
                &["1280", "960", "640", "480"],
                match o.gif_edge {
                    1280 => 0,
                    640 => 2,
                    480 => 3,
                    _ => 1,
                },
            ),
            Self::GifFps => (
                "gif-fps",
                "GIF 帧率",
                &["10 FPS", "15 FPS", "20 FPS"],
                match o.gif_fps {
                    10 => 0,
                    20 => 2,
                    _ => 1,
                },
            ),
        }
    }
    fn set(self, o: &mut ExportOptions, i: usize) {
        match self {
            Self::Format => o.format = ["mp4", "gif", "webm"][i].into(),
            Self::Resolution => o.edge = [0, 1920, 1280, 854][i],
            Self::Quality => o.quality = i,
            Self::Fps => o.fps = [0, 30, 60][i],
            Self::GifEdge => o.gif_edge = [1280, 960, 640, 480][i],
            Self::GifFps => o.gif_fps = [10, 15, 20][i],
        }
    }
}

impl Page {
    fn export_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let o = &p.options;
        let gif = o.format == "gif";
        let settings: &[Setting] = if gif {
            &[Setting::Format, Setting::GifEdge, Setting::GifFps]
        } else {
            &[
                Setting::Format,
                Setting::Resolution,
                Setting::Quality,
                Setting::Fps,
            ]
        };
        let mut fields = row();
        for &setting in settings {
            let (id, title, labels, index) = setting.choices(o);
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(note(title))
                    .child(self.picker.button(
                        id,
                        tr(title).to_owned(),
                        tr(labels[index]).to_owned(),
                        125.,
                        true,
                        Some(index.to_string()),
                        move || {
                            labels
                                .iter()
                                .enumerate()
                                .map(|(i, label)| (Some(i.to_string()), tr(*label).to_owned()))
                                .collect()
                        },
                        move |this, key, _w, cx| {
                            let Some(index) = key
                                .and_then(|key| key.parse::<usize>().ok())
                                .filter(|index| *index < labels.len())
                            else {
                                return;
                            };
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            setting.set(&mut p.options, index);
                            p.changed();
                            cx.notify();
                        },
                        cx,
                    )),
            );
        }
        let dims = o
            .dimensions(p.dimensions.0, p.dimensions.1)
            .map(|(x, y)| format!("{x} × {y}  ·  "))
            .unwrap_or_default();
        let total = p.timeline.total();
        toolbar::group()
            .gap(px(9.))
            .py(px(14.))
            .min_w_0()
            .child(title("导出设置").text_size(px(15.)))
            .child(fields)
            .child(note(format!(
                "{}  {dims}{}",
                tr("成片尺寸与时长"),
                stamp(total)
            )))
            .when(gif, |d| d.child(note("GIF 无声音，最长 60 秒。")))
            .when_some(o.check(total).err(), |d, e| {
                d.child(note(e).text_color(rgb(0xb42318)))
            })
            .child(note("导出使用当前选区，原片保留，可多次导出。"))
    }

    fn track_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let mut panel = toolbar::group()
            .py(px(14.))
            .gap(px(9.))
            .min_w_0()
            .child(title("声音").text_size(px(15.)));
        if !p.has_audio {
            return panel.child(note("无声"));
        }
        panel = panel.child(note("预览和导出使用当前音轨设置。"));
        let split = !p.system_track.is_empty() || !p.microphone_track.is_empty();
        for (i, (visible, label, mute, gain)) in [
            (!split, "音频", p.mute, p.volume),
            (
                !p.system_track.is_empty(),
                "系统音轨",
                p.system_mute,
                p.system_volume,
            ),
            (
                !p.microphone_track.is_empty(),
                "麦克风音轨",
                p.microphone_mute,
                p.microphone_volume,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if !visible {
                continue;
            }
            panel = panel.child(
                self.spot(label, row())
                    .child(note(label))
                    .child(
                        control(
                            ("track-mute", i),
                            if mute { "取消静音" } else { "静音音轨" },
                            mute,
                        )
                        .tab_index(0)
                        .on_click(cx.listener(
                            move |this, _, _, cx| match i {
                                1 => this.player_toggle_system_mute(cx),
                                2 => this.player_toggle_microphone_mute(cx),
                                _ => this.player_toggle_mute(cx),
                            },
                        )),
                    )
                    .child(self.picker.button(
                        ["track-volume", "track-volume-system", "track-volume-microphone"][i.min(2)],
                        tr("音量").to_owned(),
                        tr(volume_key(gain)).to_owned(),
                        platform_win::locale::pick(104., 132., 104.),
                        true,
                        Some(gain.to_string()),
                        || {
                            VOLUME_LEVELS
                                .iter()
                                .map(|volume| (
                                    Some(volume.to_string()),
                                    tr(volume_key(*volume)).to_owned(),
                                ))
                                .collect()
                        },
                        move |this, key, _w, cx| {
                            let Some(volume) = key
                                .and_then(|key| key.parse::<u32>().ok())
                                .filter(|volume| VOLUME_LEVELS.contains(volume))
                            else {
                                return;
                            };
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            match i {
                                1 => p.system_volume = volume,
                                2 => p.microphone_volume = volume,
                                _ => p.volume = volume,
                            }
                            this.apply_mix(cx);
                        },
                        cx,
                    )),
            );
        }
        panel
    }

    fn canvas_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let style = p.options.canvas;
        let mut panel = toolbar::group()
            .py(px(14.))
            .gap(px(9.))
            .min_w_0()
            .child(
                row()
                    .child(title("演示增强").text_size(px(15.)))
                    .child(div().flex_1())
                    .child(
                        control("frame-default", "恢复默认", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.adjust_frame(|c| *c = Default::default(), cx);
                            },
                        )),
                    ),
            )
            .child(
                row()
                    .child(
                        switch("frame-on", "背景画布", style.enabled)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_frame(|c| c.enabled = !c.enabled, cx)
                            })),
                    )
                    .child(note("背景画布")),
            );
        if !style.enabled {
            return panel;
        }
        let mut colors = row().child(note("背景"));
        let selected = style
            .custom_color
            .unwrap_or(host_recording::Presentation::COLORS[style.background]);
        for (i, color) in host_recording::Presentation::COLORS.into_iter().enumerate() {
            colors = colors.child(
                div()
                    .id(("frame-color", i))
                    .role(Role::Button)
                    .tab_index(0)
                    .aria_label(format!("#{color:06X}"))
                    .aria_selected(color == selected)
                    .cursor_pointer()
                    .rounded_md()
                    .border_1()
                    .p(px(2.))
                    .border_color(rgb(if color == selected {
                        0x1670d2
                    } else {
                        0xd7e1ec
                    }))
                    .child(
                        div()
                            .w(px(33.))
                            .h(px(20.))
                            .rounded_sm()
                            .bg(gpui::rgb(color)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.adjust_frame(
                            |c| {
                                c.background = i;
                                c.custom_color = None;
                            },
                            cx,
                        )
                    })),
            );
        }
        colors = colors
            .child(
                control("custom-bg", "自定义颜色", style.custom_color.is_some())
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(color) = handle(w).and_then(|owner| {
                            highlighter_host::settings::pick_accent(owner, selected)
                        }) {
                            this.adjust_frame(|c| c.custom_color = Some(color), cx);
                        }
                    })),
            )
            .child(
                div()
                    .size(px(16.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(0xd7e1ec))
                    .bg(gpui::rgb(selected)),
            )
            .child(note(format!("#{selected:06X}")));
        panel = panel.child(colors);
        for (field, label, value, limit) in [
            ("frame-padding", "边距", style.padding, 20u32),
            ("frame-radius", "圆角", style.radius, 24u32),
        ] {
            let percent = field == "frame-padding";
            let suffix = if percent { "%" } else { " px" };
            panel = panel.child(
                row().child(note(label)).child(self.picker.button(
                    field,
                    tr(label).to_owned(),
                    format!("{value}{suffix}"),
                    100.,
                    true,
                    Some(value.to_string()),
                    move || {
                        (0..=limit)
                            .map(|n| (Some(n.to_string()), format!("{n}{suffix}")))
                            .collect()
                    },
                    move |this, key, _w, cx| {
                        let Some(index) = key
                            .and_then(|key| key.parse::<u32>().ok())
                            .filter(|index| *index <= limit)
                        else {
                            return;
                        };
                        this.adjust_frame(
                            |c| {
                                if percent {
                                    c.padding = index;
                                } else {
                                    c.radius = index;
                                }
                            },
                            cx,
                        );
                    },
                    cx,
                )),
            );
        }
        panel.child(
            row()
                .child(
                    switch("frame-shadow", "阴影", style.shadow)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.adjust_frame(|c| c.shadow = !c.shadow, cx)
                        })),
                )
                .child(note("阴影")),
        )
    }

    fn adjust_frame(
        &mut self,
        update: impl FnOnce(&mut host_recording::Presentation),
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let before = p.options.canvas;
        update(&mut p.options.canvas);
        if p.options.canvas != before {
            p.changed();
            let position = player_position(p);
            self.player_seek_to(position, cx);
        }
    }

    fn annotations_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let mut panel = toolbar::group()
            .py(px(14.))
            .gap(px(8.))
            .child(title("标注文字").text_size(px(15.)))
            .child(
                self.spot("标注文字", row())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0xd7e1ec))
                            .overflow_hidden()
                            .child(p.annotation_input.clone()),
                    )
                    .child(
                        search::mark(self.hit.as_ref(), &["添加标注"], control("annotation-add", "添加标注", false))
                            .tab_index(0)
                            .on_click(
                                cx.listener(|this, _, w, cx| this.player_add_annotation(w, cx)),
                            ),
                    ),
            );
        for (i, a) in p.annotations.iter().enumerate() {
            let t = a.start_ms;
            panel = panel.child(
                row()
                    .child(
                        div()
                            .id(("annotation-seek", i))
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .child(
                                note(format!("{} – {}   {}", stamp(t), stamp(a.end_ms), a.text))
                                    .truncate(),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.player_seek_to(t, cx)),
                            ),
                    )
                    .child(
                        search::mark(self.hit.as_ref().filter(|_| i == 0), &["删除标注"],
                            control(("annotation-delete", i), "删除标注", false)).on_click(
                            cx.listener(move |this, _, _, cx| this.player_remove_annotation(i, cx)),
                        ),
                    ),
            );
        }
        panel
    }

    fn idle_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let mut panel = toolbar::group()
            .py(px(14.))
            .gap(px(8.))
            .child(
                row()
                    .child(title("空闲片段").text_size(px(15.)))
                    .when(p.idle_cancel.is_some(), |r| {
                        r.child(note("正在分析空闲片段…")).child(
                            control("idle-cancel", "取消分析", false).on_click(cx.listener(
                                |this, _, _, _| {
                                    if let Some(cancel) =
                                        this.player.as_ref().and_then(|p| p.idle_cancel.as_ref())
                                    {
                                        cancel.0.store(true, Ordering::Release);
                                    }
                                },
                            )),
                        )
                    })
                    .when(
                        p.idle_cancel.is_none() && !p.exporting && !self.status.active(),
                        |r| {
                            r.child(
                                control("idle", "分析画面静止片段", false)
                                    .tab_index(0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.player_analyze_idle(false, cx)
                                    })),
                            )
                            .when(
                                p.has_audio && !p.timeline.clips.is_empty(),
                                |r| {
                                    r.child(
                                        control("cut-silence", "一键移除无声停顿", false)
                                            .tab_index(0)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.player_analyze_idle(true, cx)
                                            })),
                                    )
                                },
                            )
                        },
                    ),
            )
            .child(note(if p.has_audio {
                "静止片段由你逐段移除。一键移除按原片声音判断，可能剪掉无声演示，可撤销。"
            } else {
                "原片无音轨，仅分析画面静止的片段。"
            }))
            .when_some(p.idle_note.as_ref(), |d, msg| {
                d.child(note(platform_win::locale::tr_error(msg)))
            });
        for (i, span) in p
            .idle_suggestions
            .iter()
            .enumerate()
            .filter(|(_, span)| {
                p.timeline
                    .clips
                    .iter()
                    .any(|c| c.end > span.start_ms && c.start < span.end_ms)
            })
            .take(20)
        {
            let clip = Clip {
                start: span.start_ms,
                end: span.end_ms,
            };
            panel = panel.child(
                row()
                    .child(note(format!("{} – {}", stamp(clip.start), stamp(clip.end))))
                    .child(control(("idle-play", i), "定位", false).on_click(
                        cx.listener(move |this, _, _, cx| this.player_seek_to(clip.start, cx)),
                    ))
                    .child(control(("idle-skip", i), "移除此段", false).on_click(
                        cx.listener(move |this, _, _, cx| this.edit_cut(Cut::Skip(clip), cx)),
                    )),
            );
        }
        panel
    }

    pub(super) fn editor_panel(&self, p: &PlayerState, width: f32, cx: &mut Context<Self>) -> Div {
        let pos = player_position(p);
        let status = if p.save_error.is_some() {
            "保存失败"
        } else if p.dirty.is_some() {
            "未保存"
        } else if p.draft {
            "已自动保存"
        } else {
            "录制剪辑"
        };
        let identity = if let Some((_, field)) = &self.rename {
            row()
                .min_w(px(220.))
                .flex_1()
                .child(div().min_w(px(110.)).flex_1().child(field.clone()))
                .child(
                    control("name-ok", "保存", true)
                        .on_click(cx.listener(|this, _, _, cx| this.save_rename(cx))),
                )
                .child(control("name-cancel", "取消", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.rename = None;
                        cx.notify();
                    },
                )))
                .into_any_element()
        } else {
            div()
                .id("editor-name")
                .tab_index(0)
                .role(Role::Button)
                .aria_label(tr("重命名"))
                .cursor_pointer()
                .flex_1()
                .min_w(px(140.))
                .truncate()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(p.name.clone())
                .hover(|d| d.text_color(rgb(0x155fb0)))
                .on_click(cx.listener(|this, _, w, cx| {
                    let Some(p) = &this.player else { return };
                    let f = input::field(cx, w, "项目名称", "项目名称", 0, p.name.clone());
                    f.update(cx, |field, cx| {
                        field.compact = true;
                        field.focus_and_select_all(w, cx);
                    });
                    this.rename = Some((p.project_id.clone(), f));
                    cx.notify();
                }))
                .into_any_element()
        };
        let mut header = row()
            .child(identity)
            .child(note(status))
            .when(p.dirty.is_some(), |h| {
                h.child(
                    control("save-now", "保存编辑记录", false)
                        .on_click(cx.listener(|this, _, _, cx| this.player_save_edit(cx))),
                )
            })
            .child(
                control("project-folder", "打开素材文件夹", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(p) = this.player.as_mut() {
                            p.error = highlighter_host::local_search::reveal_path(&p.path)
                                .err()
                                .map(str::to_owned);
                            cx.notify();
                        }
                    })),
            )
            .when(!self.status.active(), |h| {
                h.child(
                    control("record-again", "重新录制", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.player_close(cx);
                            if this.player.is_none() {
                                this.hit = None;
                                this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                            }
                        })),
                )
            })
            .child(
                control("back-to-projects", "返回录屏记录", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.player_close(cx))),
            );
        let export = if p.exporting {
            control("cancel-export", "取消导出", false)
                .on_click(cx.listener(|this, _, _, cx| this.player_cancel_export(cx)))
        } else if p.options.check(p.timeline.total()).is_ok() {
            control("export", "导出", true)
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.player_start_export(cx)))
        } else {
            control("export", "导出", false)
                .cursor_default()
                .opacity(0.5)
        };
        header = header.child(export);
        let mut body = div().flex().flex_col().gap(px(10.)).child(header);
        // These details belong to the last take, never to an unrelated draft
        // that happened to be open when the recording ended.
        let s = &self.status;
        if matches!(s.phase, host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL)
            && s.error_code != host_recording::ERROR_INDEX
            && self.last_output.as_deref() == Some(p.path.as_str())
        {
            if s.phase == host_recording::PHASE_PARTIAL {
                let detail = format!(
                    "{} · {}",
                    tr(host_recording::result_label(s.phase)),
                    tr(host_recording::error_key(s.error_code))
                );
                body = body.child(note(detail).text_color(rgb(0xb56a00)));
            }
            if s.audio_known && s.audio_warning != 0 {
                body = body.child(
                    note(host_recording::audio_warning_key(s.audio_warning))
                        .text_color(rgb(0xb56a00)),
                );
            }
        }
        if let Some(err) = p.save_error {
            body = body.child(
                row()
                    .child(note(err).text_color(rgb(0xb42318)))
                    .child(control("retry-save", "重试", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                p.changed();
                            }
                            this.player_save_edit(cx);
                        },
                    )))
                    .child(control("discard-edit", "放弃未保存的更改", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                p.save_error = None;
                            }
                            this.player_close(cx);
                            this.refresh_projects(cx);
                        }),
                    )),
            );
        }
        if let Some(progress) = &p.export_progress {
            let n = progress.load(Ordering::Relaxed).min(1000);
            body = body.child(
                row()
                    .child(note(format!("{} {}%", tr("导出中"), n / 10)))
                    .child(
                        div()
                            .flex_1()
                            .h(px(5.))
                            .rounded_full()
                            .bg(rgb(0xd7e1ec))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(gpui::relative(n as f32 / 1000.))
                                    .bg(rgb(0x155fb0)),
                            ),
                    ),
            );
        }
        if let Some(msg) = &p.export_note {
            body = body.child(note(platform_win::locale::tr_error(msg)));
        }
        if !p.output.is_empty() {
            body =
                body.child(
                    row()
                        .child(control("export-play", "播放成片", false).on_click(
                            cx.listener(|this, _, _, cx| this.open_video(true, false, cx)),
                        ))
                        .child(control("export-reveal", "定位成片", false).on_click(
                            cx.listener(|this, _, _, cx| this.open_video(true, true, cx)),
                        )),
                );
        }
        let mut stage = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px((width * 0.41).clamp(180., 350.)))
            .bg(rgb(0x101317))
            .rounded_lg()
            .overflow_hidden();
        if let Some(image) = &p.image {
            stage = stage.child(
                gpui::img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            );
        } else {
            stage = stage.child(
                note(if p.loading {
                    "正在加载画面…"
                } else {
                    "无画面"
                })
                .text_color(rgb(0xe3ebf6)),
            );
        }
        if p.pick_zoom.is_some() {
            return body
                .child(self.pick_on_stage(stage, p, cx))
                .child(
                    row()
                        .child(note("点击原片画面选择放大焦点，按 Esc 取消。"))
                        .child(control("cancel-zoom-pick", "取消", false).on_click(
                            cx.listener(|this, _, _, cx| this.finish_zoom_pick(None, cx)),
                        )),
                )
                .when_some(p.error.as_ref(), |d, e| {
                    d.child(note(platform_win::locale::tr_error(e)).text_color(rgb(0xb42318)))
                });
        }
        if let Some(a) = p
            .annotations
            .iter()
            .find(|a| a.start_ms <= pos && pos < a.end_ms)
        {
            stage = stage.child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .max_w_full()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_md()
                    .bg(rgb(0x000000).alpha(0.7))
                    .text_color(rgb(0xffffff))
                    .text_size(px(16.))
                    .child(a.text.clone()),
            );
        }
        let transport = row()
            .child(
                control("editor-play", if p.playing { "暂停" } else { "播放" }, true)
                    .on_click(cx.listener(|this, _, w, cx| this.player_toggle(w, cx))),
            )
            .child(
                control("editor-prev", "后退 5 秒", false)
                    .on_click(cx.listener(|this, _, _, cx| this.player_step(-5000, cx))),
            )
            .child(
                control("editor-next", "前进 5 秒", false)
                    .on_click(cx.listener(|this, _, _, cx| this.player_step(5000, cx))),
            )
            .child(
                control("editor-original", "播放原片", false)
                    .on_click(cx.listener(|this, _, _, cx| this.open_video(false, false, cx))),
            )
            .child(
                if p.pin_task.is_some() || p.loading || p.timeline.clips.is_empty() {
                    control("pin-frame", "贴出当前帧", false)
                        .opacity(0.5)
                        .cursor_default()
                } else {
                    control("pin-frame", "贴出当前帧", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, w, cx| this.pin_current_frame(w, cx)))
                },
            )
            .child(note("空格播放或暂停，左右键跳转，Ctrl+Z/Y 撤销或重做。"));
        let cards = div()
            .grid()
            .grid_cols(if width >= 670. { 2 } else { 1 })
            .gap(px(10.))
            .child(self.spot("剪辑与导出", self.export_panel(p, cx)))
            .child(self.canvas_panel(p, cx));
        body.child(self.spot("内置播放器", stage))
            .child(transport)
            .when_some(p.error.as_ref(), |d, e| {
                d.child(note(platform_win::locale::tr_error(e)).text_color(rgb(0xb42318)))
            })
            .child(self.timeline_panel(p, cx))
            .child(cards)
            .child(self.zoom_panel(p, cx))
            .child(self.spot("音轨", self.track_panel(p, cx)))
            .child(self.annotations_panel(p, cx))
            .child(self.spot("分析空闲片段", self.idle_panel(p, cx)))
    }

    fn pin_current_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.pin_task.is_some() {
            return;
        }
        let pos = player_position(p);
        let Some(clip) = p
            .timeline
            .clips
            .iter()
            .min_by_key(|c| pos.abs_diff(pos.clamp(c.start, c.end - 1)))
        else {
            return;
        };
        let time = pos.clamp(clip.start, clip.end.saturating_sub(40).max(clip.start));
        let path = p.path.clone();
        if u64::from(p.dimensions.0) * u64::from(p.dimensions.1) > 9_000_000 {
            p.error = Some("当前帧超过贴图的 900 万像素限制".into());
            cx.notify();
            return;
        }
        p.playing = false;
        p.play_started = None;
        p.session = None;
        p.position_ms = time;
        p.error = None;
        p.pin_task = Some(cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let png = host_recording::pin_frame_png(&path, time)?;
                    let width =
                        u32::from_be_bytes(png[16..20].try_into().map_err(|_| "无法读取原片帧")?);
                    let height =
                        u32::from_be_bytes(png[20..24].try_into().map_err(|_| "无法读取原片帧")?);
                    if u64::from(width) * u64::from(height) > 9_000_000 {
                        return Err("当前帧超过贴图的 900 万像素限制");
                    }
                    let mut pixels =
                        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                            .map_err(|_| "无法读取原片帧")?
                            .into_rgba8()
                            .into_raw();
                    for px in pixels.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    highlighter_host::image_pin::ImagePin::prepare(width, height, &pixels)
                        .ok_or("贴图准备失败")
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this.visible {
                    return;
                }
                let Some(p) = this.player.as_mut() else {
                    return;
                };
                p.pin_task = None;
                if p.position_ms == time && !p.playing {
                    p.error = match result {
                        Ok(job) => {
                            if handle(w).is_some_and(|hwnd| job.send(hwnd)) {
                                None
                            } else {
                                Some("无法贴出当前帧，请保持主窗口在前台".into())
                            }
                        }
                        Err(err) => Some(err.into()),
                    };
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_video(&mut self, exported: bool, reveal: bool, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let file = if exported { &p.output } else { &p.path };
        if !matches!(
            std::path::Path::new(file)
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("mp4" | "webm" | "gif")
        ) {
            p.error = Some("无效的文件路径".into());
        } else if reveal {
            p.error = highlighter_host::local_search::reveal_path(file)
                .err()
                .map(str::to_owned);
        } else {
            p.position_ms = player_position(p);
            p.playing = false;
            p.play_started = None;
            p.session = None;
            p.loading = false;
            p.error = highlighter_host::local_search::open_path(file)
                .err()
                .map(str::to_owned);
        }
        cx.notify();
    }
}

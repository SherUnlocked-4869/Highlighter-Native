//! Project actions, preview and export inspector. Timeline edits live in timeline.rs.
use super::*;
use host_recording::{AudioRoute, Clip, ExportOptions};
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
                    .child(self.picker.setting(
                        id, title, labels, index, 125., true, cx,
                        move |this, index, _w, cx| {
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            setting.set(&mut p.options, index);
                            p.audio.prompt = None;
                            p.changed(cx);
                            cx.notify();
                        },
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
        let audio = &p.audio;
        let mix = &audio.mix;
        if !mix.mixed_audio {
            return panel.child(note("原片无声"));
        }
        panel = panel.child(note(if audio.route == AudioRoute::Silent {
            "全部音轨已静音"
        } else if audio.incomplete() {
            "分轨不全，暂时无法单独调整音轨。"
        } else {
            "预览和导出使用当前音轨设置。"
        }));
        if audio.needs_unmute() {
            return panel.child(row().child(
                control("unmute-all", "取消全部静音", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.prompt_audio(AudioAction::Unmute, cx);
                    })),
            ));
        }
        if audio.split && mix.mute {
            panel = panel.child(row().child(
                control("unmute-mix", "取消静音", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.player_toggle_mute(0, cx))),
            ));
        }
        for (i, (visible, label, mute, gain)) in [
            (!audio.split, "音频", mix.mute, mix.volume_percent),
            (
                audio.has_track(host_recording::AUDIO_TRACK_SYSTEM),
                if audio.application { "应用音轨" } else { "系统音轨" },
                mix.system_mute,
                mix.system_volume_percent,
            ),
            (
                audio.has_track(host_recording::AUDIO_TRACK_MIC),
                "麦克风音轨",
                mix.microphone_mute,
                mix.microphone_volume_percent,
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
                        .on_click(cx.listener(move |this, _, _, cx| this.player_toggle_mute(i, cx))),
                    )
                    .child(self.numeric_control(
                        ["track-volume", "track-volume-system", "track-volume-microphone"][i],
                        "音量", gain, VOLUME_LEVELS, |v| tr(volume_key(v)).to_owned(),
                        platform_win::locale::pick(104., 132., 104.), cx,
                        move |this, volume, cx| {
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            let mix = &mut p.audio.mix;
                            match i {
                                1 => mix.system_volume_percent = volume,
                                2 => mix.microphone_volume_percent = volume,
                                _ => mix.volume_percent = volume,
                            }
                            this.apply_mix(cx);
                        },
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
                    .rounded(general::edge(6.))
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
                row().child(note(label)).child(self.numeric_control(
                    field, label, value, 0..=limit, |v| format!("{v}{suffix}"), 100., cx,
                    move |this, index, cx| {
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
            p.changed(cx);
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
                            .rounded(general::edge(6.))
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
                                p.audio.mix.mixed_audio && !p.timeline.clips.is_empty(),
                                |r| {
                                    r.child(
                                        control(
                                            "idle-both",
                                            platform_win::locale::pick(
                                                "只找无声且静止",
                                                "Silent and still",
                                                "只找無聲且靜止",
                                            ),
                                            false,
                                        )
                                        .tab_index(0)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.analyze_pauses(cx)),
                                        ),
                                    )
                                    .child(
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
            .child(note(if p.audio.mix.mixed_audio {
                "静止片段由你逐段移除。一键移除按原片声音判断，可能剪掉无声演示，可撤销。"
            } else {
                "原片无音轨，仅分析画面静止的片段。"
            }))
            .when_some(p.idle_note.as_ref(), |d, msg| {
                d.child(note(platform_win::locale::tr_error(msg)))
            });
        if let Some(review) = &p.pauses {
            return panel.child(self.pause_panel(p, review, cx));
        }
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
        if let Some(s) = &p.steps {
            return self.step_panel(s, width, cx);
        }
        let pos = player_position(p);
        let status = if p.draft.error.is_some() {
            "保存失败"
        } else if p.draft.saving {
            "正在保存剪辑…"
        } else if p.draft.dirty.is_some() {
            "未保存"
        } else if p.draft.saved {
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
                .hover(|d| d.text_color(field_focus_color()))
                .focus_visible(|d| d.text_color(field_focus_color()).underline())
                .on_click(cx.listener(|this, _, w, cx| {
                    let Some(p) = &this.player else { return };
                    let f = input::field(cx, w, "项目名称", "项目名称", 0, p.name.clone());
                    f.update(cx, |field, cx| {
                        field.compact = true;
                        field.focus_and_select_all(w, cx);
                    });
                    this.rename = Some((p.target.clone(), f));
                    cx.notify();
                }))
                .into_any_element()
        };
        let mut header = row()
            .child(identity)
            .child(note(status))
            .when(p.draft.dirty.is_some() && !p.draft.saving && p.draft.error.is_none() && !p.exporting, |h| {
                h.child(
                    control("save-now", "保存编辑记录", false)
                        .on_click(cx.listener(|this, _, _, cx| this.player_save_edit(cx))),
                )
            })
            .child(
                control("project-folder", "打开素材文件夹", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_video(false, true, cx);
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
                .on_click(cx.listener(|this, _, _, cx| this.player_start_export(false, cx)))
        } else {
            control("export", "导出", false)
                .cursor_default()
                .opacity(0.5)
        };
        header = header.child(export);
        let mut body = div().flex().flex_col().gap(px(10.)).child(header);
        if let Some(warning) = &p.audio.warning {
            body = body.child(note(warning.clone()).text_color(rgb(0x9c580c)));
        }
        if let Some(notice) = self.audio_notice(p, cx) {
            body = body.child(notice);
        }
        if !self.status.active() {
            if let Some(notice) = self.recovery_notice() {
                body = body.child(notice);
            }
            if let Some(message) = &self.message {
                body = body.child(note(platform_win::locale::tr_error(message)).text_color(rgb(0xb42318)));
            }
        }
        // These details belong to the last take, never to an unrelated draft
        // that happened to be open when the recording ended.
        let s = &self.status;
        if matches!(s.phase, host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL)
            && s.error_code != host_recording::ERROR_INDEX
            && self.last_output.as_deref() == Some(p.target.path.as_str())
        {
            if s.phase == host_recording::PHASE_PARTIAL {
                let detail = format!(
                    "{} · {}",
                    tr(host_recording::result_label(s.phase)),
                    tr(host_recording::error_key(s.error_code))
                );
                body = body.child(note(detail).text_color(rgb(0xb56a00)));
            }
            // Track publication can be repaired after the last take. Only the
            // refreshed project above knows whether recovery is still needed.
            if s.audio_known && s.audio_warning != 0
                && s.audio_warning != host_recording::AUDIO_WARNING_TRACK_SAVE
            {
                body = body.child(
                    note(host_recording::audio_warning_key(s.audio_warning))
                        .text_color(rgb(0xb56a00)),
                );
            }
        }
        if p.draft.blocked {
            body = body.child(note("剪辑尚未保存，请等待保存完成或重试后再离开。").text_color(rgb(0xb42318)));
        }
        if let Some(err) = p.draft.error {
            body = body.child(
                row()
                    .child(note(err).text_color(rgb(0xb42318)))
                    .child(control("retry-save", "重试", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.player_save_edit(cx);
                        },
                    )))
                    .child(control("discard-edit", "放弃未保存的更改", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.discard_draft(cx);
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
            .rounded(general::edge(8.))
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
                    .rounded(general::edge(6.))
                    .bg(gpui::rgb(0x000000).alpha(0.7))
                    .text_color(gpui::rgb(0xffffff))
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.player.as_ref().is_some_and(|p| p.audio.original_bypasses_edits()) {
                            this.prompt_audio(AudioAction::Original, cx);
                        } else {
                            this.open_video(false, false, cx);
                        }
                    })),
            )
            .child(
                if p.pin_task.is_some() || p.loading || p.presented.is_none() {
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
        if p.pin_task.is_some() || p.loading {
            return;
        }
        let Some(point) = p.presented else { return };
        let time = point.time_ms();
        let path = p.target.path.clone();
        if u64::from(p.dimensions.0) * u64::from(p.dimensions.1) > 9_000_000 {
            p.error = Some("当前帧超过贴图的 900 万像素限制".into());
            cx.notify();
            return;
        }
        let clips = p.timeline.clips.clone();
        let confirmed = outside(&clips, time).then(|| w.prompt(
            gpui::PromptLevel::Warning,
            tr("这一帧位于已剪掉的区间，仍要贴出原片画面吗？"),
            Some(&stamp(time)),
            &[tr("取消"), tr("贴出当前帧")],
            cx,
        ));
        if p.playing {
            p.position_ms = player_position(p);
            p.playing = false;
            p.play_started = None;
            p.stop_preview(cx);
        }
        let head = p.position_ms;
        p.error = None;
        p.pin_task = Some(cx.spawn_in(w, async move |this, cx| {
            if let Some(confirm) = confirmed {
                let proceed = matches!(confirm.await, Ok(1));
                let valid = this.update(cx, |this,cx| {
                    let Some(p) = this.player.as_mut() else { return false };
                    let valid = proceed && this.visible && !p.playing && !p.loading &&
                        p.presented == Some(point) && p.timeline.clips == clips && head == p.position_ms;
                    if !valid {
                        p.pin_task = None;
                        cx.notify();
                    }
                    valid
                });
                if !valid.unwrap_or(false) { return; }
            }
            let result = cx
                .background_spawn(async move {
                    let png = point.png(&path)?;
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
                let Some(p) = this.player.as_mut() else {
                    return;
                };
                p.pin_task = None;
                if this.visible && p.position_ms == head && !p.playing && !p.loading
                    && p.presented == Some(point) && p.timeline.clips == clips {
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

    pub(super) fn open_video(&mut self, exported: bool, reveal: bool, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let target = p.target.clone();
        let file = if exported { p.output.clone() } else { p.target.path.clone() };
        if !matches!(
            std::path::Path::new(&file)
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("mp4" | "webm" | "gif")
        ) {
            p.error = Some("无效的文件路径".into());
        } else {
            if !reveal {
                p.position_ms = player_position(p);
                p.playing = false;
                p.play_started = None;
                p.stop_preview(cx);
                p.loading = false;
            }
            self.open_file(target, file, reveal, cx);
        }
        cx.notify();
    }
}

fn outside(clips: &[Clip], time: u64) -> bool {
    !clips.iter().any(|clip| clip.contains(time))
}

#[test]
fn pin_checks_presentation_time_without_clamping_to_kept_intervals() {
    let clips = [Clip { start: 0, end: 500 }, Clip { start: 1500, end: 2500 }];
    for t in [0, 480, 499, 1500, 2300, 2499] { assert!(!outside(&clips,t)); }
    for t in [500, 700, 1300, 1499, 2500] { assert!(outside(&clips,t)); }
}

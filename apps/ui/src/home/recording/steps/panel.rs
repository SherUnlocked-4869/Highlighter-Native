use super::*;
use timeline::stamp;

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}
fn column() -> Div {
    div().flex().flex_col().min_w_0().gap(px(10.))
}

impl Page {
    fn task_from_step(&mut self, visit: &Arc<()>, time: u64, w: &Window, cx: &mut Context<Self>) {
        if self.status.active() {
            return;
        }
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let Some(s) = p.steps.as_mut() else {
            return;
        };
        let Some(source) = s.source else {
            return;
        };
        if !Arc::ptr_eq(&s.visit, visit)
            || s.loading
            || s.phase != Phase::Edit
            || s.discard
            || !s.rows[s.at].included
            || s.rows[s.at].time != time
            || s.image.is_none()
        {
            return;
        }
        let field = s.field.read(cx);
        if field.composing() || field.selecting() {
            return;
        }
        let result = highlighter_host::todo::ingress::marker(&p.target.id, source, time).and_then(
            |mut draft| {
                let caption = field.query().trim();
                if !caption.is_empty() {
                    draft.text = caption.to_owned();
                }
                crate::todo::import::present(w, draft)
            },
        );
        if let Err(message) = result {
            s.error = Some(message);
            cx.notify();
        }
    }

    pub(in crate::home::recording) fn step_panel(
        &self,
        s: &Review,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let total = s.count();
        let checked = s.checked();
        let header = row()
            .child(toolbar::heading("图文步骤"))
            .child(note(format!("{} {checked} / {total}", tr("已复核"))))
            .child(div().flex_1())
            .when(!s.writing() && !s.discard, |r| {
                r.child(
                    control("steps-leave", "返回剪辑", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.end_steps(false, cx);
                        },
                    )),
                )
            });
        let mut panel = column().child(header);
        if s.discard {
            return panel
                .child(note(
                    "返回将丢弃本次步骤说明和复核进度。已导出的文件不会删除。",
                ))
                .child(
                    row()
                        .child(
                            control("steps-stay", "继续整理", true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(s) = this.steps_mut() {
                                        s.discard = false;
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(control("steps-discard", "放弃本次整理", false).on_click(
                            cx.listener(|this, _, w, cx| {
                                this.end_steps(true, cx);
                                w.focus(&this.focus, cx);
                            }),
                        )),
                );
        }
        if let Some(error) = s.error {
            panel = panel.child(note(error).text_color(rgb(0xb42318)));
        }
        if let Some(message) = &self.message {
            panel = panel.child(note(platform_win::locale::tr_error(message)));
        }
        if let Phase::Saved(folder) = &s.phase {
            let md = folder.join("steps.md").to_string_lossy().into_owned();
            return panel
                .child(note("步骤文档和配图已保存"))
                .child(note(md.clone()))
                .child(
                    row().child(control("steps-folder", "打开所在文件夹", true).on_click(
                        cx.listener(move |this, _, _, cx| this.reveal_saved_path(md.clone(), cx)),
                    )),
                );
        }
        if s.phase == Phase::Picking {
            return panel.child(note("正在选择保存目录…"));
        }
        if matches!(s.phase, Phase::Writing | Phase::Failed) {
            let done = s.progress.load(Ordering::Acquire);
            panel = panel.child(note(format!("{}  {done} / {total}", tr("已写入配图"))));
            if s.phase == Phase::Writing {
                return panel.child(row().child(if s.cancel.load(Ordering::Acquire) {
                    note("正在取消…").into_any_element()
                } else {
                    control("steps-cancel", "取消导出", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(s) = this.steps() {
                                s.cancel.store(true, Ordering::Release);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                }));
            }
            return panel
                .child(note(if (done as usize) < total {
                    "将从下一张继续，已写入的配图不用重新取帧。"
                } else {
                    "配图已齐，请重试写入文档或更换目录。"
                }))
                .child(
                    row()
                        .child(
                            control("steps-retry", "重试未完成步骤", true).on_click(
                                cx.listener(|this, _, _, cx| this.export_steps(None, cx)),
                            ),
                        )
                        .child(
                            control("steps-edit", "返回核对", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(s) = this.steps_mut() {
                                        s.clear_resume(cx);
                                        s.phase = Phase::Edit;
                                        s.error = None;
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
        }
        if s.phase == Phase::Confirm {
            let size: u64 = s
                .rows
                .iter()
                .filter(|m| m.included)
                .filter_map(|m| m.approved.map(|p| p.bytes))
                .sum();
            let restored = s.rows.iter().filter(|m| !m.retained && m.included).count();
            panel = panel
                .child(note(
                    "将新建文件夹，保存 steps.md 和原片 PNG 配图。不会复制或上传视频。",
                ))
                .child(note(format!(
                    "{total} PNG   ·   {:.1} MiB   ·   {} {restored}",
                    size as f64 / 1048576.,
                    tr("含已剪掉的画面")
                )))
                .child(
                    row()
                        .child(
                            control("steps-save", "选择目录并导出", true)
                                .on_click(cx.listener(|this, _, w, cx| this.step_directory(w, cx))),
                        )
                        .child(
                            control("steps-back", "返回核对", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(s) = this.steps_mut() {
                                        s.phase = Phase::Edit;
                                        s.error = None;
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            for (i, m) in s.rows.iter().filter(|m| m.included).enumerate() {
                panel = panel.child(
                    row()
                        .child(note(format!("{:02}    {}", i + 1, stamp(m.time))))
                        .when(!m.retained, |r| {
                            r.child(note("已剪掉").text_color(rgb(0xb56a00)))
                        })
                        .child(note(m.description.clone()).flex_1().min_w_0()),
                );
            }
            return panel;
        }
        self.review_step(panel, s, width, cx)
    }

    fn review_step(&self, panel: Div, s: &Review, width: f32, cx: &mut Context<Self>) -> Div {
        let m = &s.rows[s.at];
        let count = s.rows.len();
        let mut actions = row()
            .child(note(format!(
                "{} {}/{}   ·   {}",
                tr("标记"),
                s.at + 1,
                count,
                stamp(m.time)
            )))
            .when(!m.retained, |r| {
                r.child(note("已剪掉").text_color(rgb(0xb56a00)))
            });
        for (next, label, at) in [
            (false, "上个标记", s.at.checked_sub(1)),
            (true, "下个标记", (s.at + 1 < count).then_some(s.at + 1)),
        ] {
            let btn = action_button(
                ("steps-move", next as usize),
                tr(label).into(),
                false,
                !s.loading && at.is_some(),
            );
            actions = actions.child(if let Some(at) = at.filter(|_| !s.loading) {
                btn.on_click(cx.listener(move |this, _, w, cx| this.select_step(at, w, cx)))
            } else {
                btn
            });
        }
        let mut stage = div()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .h(px((width * 0.42).clamp(186., 378.)))
            .bg(rgb(0x101317))
            .rounded(general::edge(8.))
            .overflow_hidden();
        if let Some(image) = &s.image {
            stage = stage.child(
                gpui::img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            );
        } else {
            stage = stage.child(
                note(if s.loading {
                    "正在加载画面…"
                } else if m.included {
                    "无法读取原片帧"
                } else {
                    "此标记未选中，加入后可预览"
                })
                .text_color(rgb(0xdfe6ef)),
            );
        }
        let mut panel = panel
            .child(note(
                "按标记时间取原片画面，不含剪辑效果。默认只选保留片段，逐张确认后导出。",
            ))
            .child(actions)
            .child(stage);
        let editing = !s.loading && s.image.is_some() && m.included;
        let changed = s.field.read(cx).query() != m.description;
        let current_ok = m.approved.is_some() && !changed;
        let mut bar = row();
        if !s.loading {
            let at = s.at;
            let check = switch("step-include", "加入步骤", m.included).on_click(cx.listener(
                move |this, _, _, cx| {
                    let Some(s) = this.steps_mut() else { return };
                    if s.at == at && !s.loading && s.phase == Phase::Edit {
                        if !s.capture(cx) {
                            cx.notify();
                            return;
                        }
                        s.rows[at].included = !s.rows[at].included;
                        s.rows[at].approved = None;
                        this.load_step(cx);
                    }
                },
            ));
            bar = bar.child(check).child(note("加入步骤"));
            if m.included && s.image.is_none() {
                bar = bar.child(
                    control("steps-reload", "重试此帧", false)
                        .on_click(cx.listener(|this, _, _, cx| this.load_step(cx))),
                );
            }
        }
        if editing {
            panel = panel.child(div().w_full().child(s.field.clone()));
            let visit = s.visit.clone();
            let time = m.time;
            bar = bar.child(
                control("step-todo", "转为待办", false)
                    .tab_index(0)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.task_from_step(&visit, time, w, cx)),
                    ),
            );
            if current_ok {
                bar = bar.child(note("此步已复核"));
            } else {
                bar = bar.child(
                    control("step-approve", "确认此步", true)
                        .on_click(cx.listener(|this, _, w, cx| this.approve_step(w, cx))),
                );
            }
        }
        let ready = s.checked() == s.count() && s.count() != 0 && (!m.included || current_ok);
        if !s.loading && s.count() > 0 {
            let label = if ready {
                "核对并导出"
            } else {
                "定位待复核"
            };
            bar = bar.child(div().flex_1()).child(
                control("steps-check", label, ready)
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_steps(w, cx))),
            );
        }
        panel.child(bar)
    }
}

use super::*;
use platform_win::tr_format;

const MIB: u64 = 1024 * 1024;
const PAGE_SIZE: usize = 10;

pub(super) struct Review {
    plan: gallery::Cleanup,
    page: usize,
    all: bool,
    goal: Option<u64>,
}

fn excess(total: u64, limit: u32) -> Option<u64> {
    let over = total.saturating_sub(u64::from(limit) * MIB);
    (limit != 0 && over != 0).then_some(over)
}

fn summary(plan: &gallery::Cleanup) -> String {
    tr_format!(
        "{} 条 · 含原图共 {} 版 · 预计释放 {:.2} MiB · 跳过 {} 条",
        "{} captures · {} versions incl. originals · ~{:.2} MiB freed · {} skipped",
        "{} 筆 · 含原圖共 {} 版 · 預計釋放 {:.2} MiB · 跳過 {} 筆",
        plan.items().len(),
        plan.versions(),
        plan.bytes() as f64 / MIB as f64,
        plan.blocked()
    )
}

impl Gallery {
    pub(super) fn capacity_options(&self, bytes: u64, cx: &Context<Self>) -> Option<Div> {
        let over = excess(bytes, self.limit_mib);
        if !self.space_options && over.is_none() {
            return None;
        }
        let ready = !self.busy && !self.loading;
        let mut block = div()
            .flex_none()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .bg(rgb(0xffffff))
            .rounded_lg();
        if self.space_options {
            let mut choices = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(note("容量提醒"));
            for n in gallery::CAPACITIES {
                let title = match n {
                    0 => platform_win::locale::pick("关闭", "Off", "關閉").to_string(),
                    1..1024 => format!("{n} MiB"),
                    _ => format!("{} GiB", n / 1024),
                };
                choices = choices.child(
                    action_button(
                        ("cap-mib", n as usize),
                        title.into(),
                        self.limit_mib == n,
                        ready,
                    )
                    .h(px(26.))
                    .px(px(7.))
                    .text_size(px(12.))
                    .when(ready, |v| {
                        v.on_click(cx.listener(move |this, _, _, cx| {
                            if gallery::set_capacity_mib(n) {
                                this.limit_mib = n;
                                this.message.clear();
                            } else {
                                this.message = "无法保存容量提醒设置".into();
                            }
                            cx.notify();
                        }))
                    }),
                );
            }
            block = block.child(choices).child(note(
                "按各版 PNG 估算，不含缓存。容量提醒不会自动删除记录。",
            ));
        }
        if let Some(goal) = over {
            block = block.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        note(tr_format!(
                            "已超过 {} MiB 提醒值约 {:.2} MiB",
                            "About {1:.2} MiB over the {0} MiB alert",
                            "已超過 {} MiB 提醒值約 {:.2} MiB",
                            self.limit_mib,
                            goal as f64 / MIB as f64
                        ))
                        .text_color(rgb(0xad5500)),
                    )
                    .child(
                        action_button("cap-oldest", tr("预览清理最旧记录").into(), false, ready)
                            .when(ready, |v| {
                                v.on_click(cx.listener(move |this, _, w, cx| {
                                    this.remove(Removal::Capacity(goal), w, cx)
                                }))
                            }),
                    ),
            );
        }
        Some(block)
    }

    pub(super) fn remove(&mut self, scope: Removal, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading || self.cleanup.is_some() || self.pdf.is_some() {
            return;
        }
        let Some(directory) = self.directory.clone() else {
            return;
        };
        let (items, all, goal) = match scope {
            Removal::History => (self.items.clone(), true, None),
            Removal::Capacity(n) => (self.items.clone(), false, Some(n)),
            Removal::Items(items) => (items, false, None),
        };
        if items.is_empty() {
            return;
        }
        let single = !all && goal.is_none() && items.len() == 1;
        self.busy = true;
        self.thumbs.pause();
        self.message = tr("正在核对记录和版本…").into();
        w.focus(&self.focus, cx);
        cx.spawn_in(w, async move |this, cx| {
            let plan = cx
                .background_spawn(async move { gallery::Cleanup::preview(directory, items, goal) })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.message.clear();
                match plan {
                    Err(reason) => this.message = tr(reason).into(),
                    Ok(plan) if plan.items().is_empty() => {
                        this.message =
                            tr("所选记录正在编辑、已变化或无法操作，请关闭编辑器并刷新。").into();
                        this.refresh_pending = true;
                    }
                    Ok(plan) => {
                        let review = Review {
                            plan,
                            page: 0,
                            all,
                            goal,
                        };
                        if single {
                            this.confirm_cleanup(review.plan, w, cx);
                        } else {
                            this.cleanup = Some(review);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cleanup_panel(&self, cx: &Context<Self>) -> Div {
        let review = self.cleanup.as_ref().unwrap();
        let plan = &review.plan;
        let ready = !self.busy;
        let groups = plan.items().len().div_ceil(PAGE_SIZE);
        let mut rows = div()
            .id("capacity-items")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for item in plan
            .items()
            .iter()
            .skip(review.page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let versions = (0..item.version_count())
                .filter_map(|i| item.version_at(i))
                .map(|v| format!("v{v}"))
                .collect::<Vec<_>>()
                .join(" · ");
            rows = rows.child(
                div()
                    .p_2()
                    .mb_1()
                    .rounded_md()
                    .bg(rgb(0xffffff))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                note(format!("{} · {} × {}", item.date, item.width, item.height))
                                    .flex_1(),
                            )
                            .child(note(format!(
                                "{:.2} MiB",
                                item.document_bytes() as f64 / MIB as f64
                            ))),
                    )
                    .child(note(versions).text_size(px(12.))),
            );
        }
        let step = |id: &'static str, text: &'static str, delta: isize, allowed: bool| {
            action_button(id, tr(text).into(), false, ready && allowed).when(
                ready && allowed,
                |v| {
                    v.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(review) = &mut this.cleanup {
                            review.page = review.page.saturating_add_signed(delta).min(groups - 1);
                            cx.notify();
                        }
                    }))
                },
            )
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(div().child(tr(if review.all {
                "清空截图历史"
            } else {
                "清理预览"
            })))
            .child(note(summary(plan)))
            .child(note(
                "仅删除以下记录及其全部版本、标签和文字索引。保留手动保存的文件。",
            ))
            .when(review.goal.is_some_and(|goal| goal > plan.bytes()), |d| {
                d.child(
                    note("所选记录正在编辑、已变化或无法操作，请关闭编辑器并刷新。")
                        .text_color(rgb(0xb42318)),
                )
            })
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        action_button("clean-back", tr("返回").into(), false, ready).when(
                            ready,
                            |v| {
                                v.on_click(cx.listener(|this, _, _, cx| {
                                    this.cleanup = None;
                                    cx.notify();
                                }))
                            },
                        ),
                    )
                    .when(groups > 1, |d| {
                        d.child(step("clean-prev", "上一组", -1, review.page > 0))
                            .child(note(format!("{} / {groups}", review.page + 1)))
                            .child(step("clean-next", "下一组", 1, review.page + 1 < groups))
                    })
                    .child(div().flex_1())
                    .child(
                        action_button("clean-execute", tr("确认删除").into(), false, ready)
                            .text_color(rgb(0xb42318))
                            .when(ready, |v| {
                                v.on_click(cx.listener(|this, _, w, cx| {
                                    if let Some(review) = &this.cleanup {
                                        this.confirm_cleanup(review.plan.clone(), w, cx);
                                    }
                                }))
                            }),
                    ),
            )
    }

    fn confirm_cleanup(&mut self, plan: gallery::Cleanup, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let total = plan.items().len();
        let single =
            (total == 1 && self.cleanup.is_none()).then(|| plan.items()[0].thumbnail_token());
        let text = format!(
            "{}\n{}",
            summary(&plan),
            tr("原图、所有版本、文字索引和标签将被删除。手动保存的文件会保留。")
        );
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("确认删除清单内的全部版本？"),
            Some(&text),
            &[tr("取消"), tr("删除")],
            cx,
        );
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let yes = matches!(answer.await, Ok(1)) && this.upgrade().is_some();
            let removed = if yes {
                cx.background_spawn(async move { plan.remove() }).await
            } else {
                HashSet::new()
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if yes {
                    this.cleanup = None;
                    if removed.len() == total {
                        this.message = tr("已删除").into();
                        if !cx.reduce_motion()
                            && let Some(token) = single
                            && this
                                .shown()
                                .iter()
                                .any(|&i| this.items[i].thumbnail_token() == token)
                        {
                            this.departing = Some((token, std::time::Instant::now()));
                        }
                    } else {
                        this.message =
                            tr("清理中断，部分记录可能正在编辑或已变化。请刷新核对。").into();
                    }
                    if this.departing.is_none() && !removed.is_empty() {
                        this.forget_removed(&removed, cx);
                    }
                    this.force_refresh = true;
                    this.refresh(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[test]
fn capacity_is_advisory_and_never_rounds_a_full_budget_up() {
    assert_eq!(excess(u64::MAX, 0), None);
    assert_eq!(excess(256 * MIB, 256), None);
    assert_eq!(excess(256 * MIB + 1, 256), Some(1));
}

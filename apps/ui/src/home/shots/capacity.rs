use super::*;
use highlighter_host::todo::ingress::{CaptureLink, capture_links};
use platform_win::{locale::pick, tr_format};

const MIB: u64 = 1024 * 1024;
const PAGE_SIZE: usize = 10;

#[derive(Clone)]
pub(super) struct Review {
    ticket: Arc<()>,
    plan: gallery::Cleanup,
    page: usize,
    all: bool,
    goal: Option<u64>,
    links: Result<Vec<CaptureLink>, String>,
    changed: bool,
    excluded: usize,
}

impl Review {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(count: usize) -> Self {
        let items = (0..count)
            .map(|i| Item::synthetic(&format!("card-{i}"), 120, 88))
            .collect::<Vec<_>>();
        let linked = CaptureLink {
            document: items[0].document_id().to_owned(),
            task: 10,
            version: 1,
            done: false,
            trash: false,
            title: None,
        };
        Self {
            ticket: Arc::new(()),
            plan: gallery::Cleanup::synthetic(items),
            page: 0,
            all: false,
            goal: None,
            links: Ok(vec![linked]),
            changed: false,
            excluded: 0,
        }
    }

    fn exclude_linked(&mut self) {
        let Ok(links) = &mut self.links else { return };
        let ids = links
            .iter()
            .map(|v| v.document.as_str())
            .collect::<HashSet<_>>();
        self.plan.exclude(&ids);
        self.ticket = Arc::new(());
        self.excluded += ids.len();
        self.page = 0;
        links.clear();
    }

    fn refresh(&mut self) -> Result<(), &'static str> {
        self.ticket = Arc::new(());
        let next = self.plan.recheck()?;
        self.changed = next.is_some();
        if let Some(plan) = next {
            self.plan = plan;
            self.page = 0;
        }
        let links = capture_links(self.plan.items(), false);
        self.changed |= !same_links(&self.links, &links);
        self.links = links;
        Ok(())
    }
}

// A failed read can never authorize a delete, even if both errors are equal.
fn same_links(a: &Result<Vec<CaptureLink>, String>, b: &Result<Vec<CaptureLink>, String>) -> bool {
    matches!((a,b),(Ok(old),Ok(new)) if old==new)
}

enum Checked {
    Removed(HashSet<u64>),
    Review(Review),
    Cancelled,
    Failed(&'static str),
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
            .bg(gpui::rgb(general::colors().surface))
            .rounded(general::edge(10.));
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
                        .text_color(gpui::rgb(general::colors().warning)),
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
        if self.busy || self.loading || self.review_active() {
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
                .background_spawn(async move {
                    gallery::Cleanup::preview(directory, items, goal).map(|plan| {
                        let links = capture_links(plan.items(), false);
                        Review {
                            ticket: Arc::new(()),
                            plan,
                            page: 0,
                            all,
                            goal,
                            links,
                            changed: false,
                            excluded: 0,
                        }
                    })
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.message.clear();
                match plan {
                    Err(reason) => this.message = tr(reason).into(),
                    Ok(review) if review.plan.items().is_empty() => {
                        this.message =
                            tr("所选记录正在编辑、已变化或无法操作，请关闭编辑器并刷新。").into();
                        this.refresh_pending = true;
                    }
                    Ok(review) => {
                        if single && review.links.as_ref().is_ok_and(Vec::is_empty) {
                            this.confirm_cleanup(review, w, cx);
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
        let exclude_ticket = review.ticket.clone();
        let confirm_ticket = review.ticket.clone();
        let plan = &review.plan;
        let ready = !self.busy;
        let can_delete = ready && review.links.is_ok() && !plan.items().is_empty();
        let groups = plan.items().len().div_ceil(PAGE_SIZE);
        let page = review.page;
        // A different group or an exclusion, even on page zero, changes
        // which captures must be checked from the top of the review.
        let list = format!("capacity-items-{page}-{}", review.excluded);
        let mut rows = div()
            .id(gpui::SharedString::from(list))
            .debug_selector(|| format!("cleanup-group-{page}"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (index, item) in plan
            .items()
            .iter()
            .enumerate()
            .skip(review.page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let matches = review
                .links
                .as_deref()
                .map_or(&[][..], |rows| links::affected(rows, item.document_id()));
            let versions = (0..item.version_count())
                .filter_map(|i| item.version_at(i))
                .map(|v| {
                    let n = matches.iter().filter(|link| link.version == v).count();
                    if n == 0 {
                        format!("v{v}")
                    } else {
                        tr_format!("v{v}（待办 {n}）", "v{v} ({n} tasks)", "v{v}（待辦 {n}）")
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            rows = rows.child(
                div()
                    .debug_selector(|| format!("cleanup-row-{index}"))
                    .p_2()
                    .mb_1()
                    .rounded(general::edge(6.))
                    .bg(gpui::rgb(general::colors().surface))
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
                    .child(note(versions).text_size(px(12.)))
                    .when(!matches.is_empty(), |d| {
                        d.child(
                            note(links::summary(matches))
                                .text_color(gpui::rgb(general::colors().warning)),
                        )
                    }),
            );
        }
        let step = |id: &'static str, text: &'static str, delta: isize, allowed: bool| {
            action_button(id, tr(text).into(), false, ready && allowed).when(
                ready && allowed,
                |v| {
                    let ticket = review.ticket.clone();
                    let next = page.saturating_add_signed(delta).min(groups - 1);
                    v.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if !this.busy
                            && let Some(review) = &mut this.cleanup
                            && review.page == page
                            && current_click(e.click_count(), &ticket, &review.ticket)
                        {
                            review.page = next;
                            if next == 0 || next + 1 == groups {
                                w.focus(&this.focus, cx);
                            }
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
            .when(review.changed, |v| {
                v.child(
                    note(pick(
                        "记录或待办关联已变化，请重新核对清单。",
                        "Captures or links changed. Review the updated list.",
                        "記錄或待辦關聯已變更，請重新核對清單。",
                    ))
                    .text_color(gpui::rgb(general::colors().danger)),
                )
            })
            .when(review.excluded != 0, |v| {
                v.child(note(tr_format!(
                    "已排除 {} 条关联记录，未自动补选。",
                    "Excluded {} linked captures. No replacements were added.",
                    "已排除 {} 筆關聯記錄，未自動補選。",
                    review.excluded
                )))
            })
            .child(match &review.links {
                Err(reason) => {
                    note(links::failure(reason)).text_color(gpui::rgb(general::colors().danger))
                }
                Ok(rows) if rows.is_empty() => note(pick(
                    "未发现指向清单内版本的已保存待办。",
                    "No saved task points to these versions.",
                    "未發現指向清單內版本的已儲存待辦。",
                )),
                Ok(rows) => note(format!(
                    "{} · {}",
                    links::summary(rows),
                    pick(
                        "删除截图后待办仍保留，来源将失效。",
                        "Tasks will remain but lose their source.",
                        "刪除截圖後待辦仍保留，來源將失效。"
                    )
                ))
                .text_color(gpui::rgb(general::colors().danger)),
            })
            .child(note(
                "仅删除以下记录及其全部版本、标签和文字索引。保留手动保存的文件。",
            ))
            .when_some(
                review.goal.filter(|goal| *goal > plan.bytes()),
                |d, goal| {
                    let missing = (goal - plan.bytes()).div_ceil(1024);
                    d.child(
                        note(tr_format!(
                            "距目标还差 {missing} KiB",
                            "Still {missing} KiB short of target",
                            "距目標還差 {missing} KiB"
                        ))
                        .text_color(gpui::rgb(general::colors().danger)),
                    )
                },
            )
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
                    .when(
                        review.links.as_ref().is_ok_and(|links| !links.is_empty()),
                        |d| {
                            d.child(
                                action_button(
                                    "skip-linked",
                                    pick("排除关联记录", "Exclude linked", "排除關聯記錄").into(),
                                    false,
                                    ready,
                                )
                                .when(ready, |b| {
                                    b.on_click(cx.listener(
                                        move |this, e: &gpui::ClickEvent, w, cx| {
                                            if !this.busy
                                                && let Some(review) = &mut this.cleanup
                                                && current_click(
                                                    e.click_count(),
                                                    &exclude_ticket,
                                                    &review.ticket,
                                                )
                                            {
                                                review.exclude_linked();
                                                w.focus(&this.focus, cx);
                                                cx.notify();
                                            }
                                        },
                                    ))
                                }),
                            )
                        },
                    )
                    .when(review.links.is_err(), |d| {
                        d.child(
                            action_button("cleanup-recheck", tr("重试").into(), false, ready).when(
                                ready,
                                |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| this.retry_cleanup(cx)))
                                },
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        action_button("clean-execute", tr("确认删除").into(), false, can_delete)
                            .text_color(gpui::rgb(general::colors().danger))
                            .when(can_delete, |v| {
                                v.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                    if let Some(review) = &this.cleanup
                                        && current_click(
                                            e.click_count(),
                                            &confirm_ticket,
                                            &review.ticket,
                                        )
                                    {
                                        this.confirm_cleanup(review.clone(), w, cx);
                                    }
                                }))
                            }),
                    ),
            )
    }

    fn retry_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(mut review) = self.cleanup.clone() else {
            return;
        };
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let review = cx
                .background_spawn(async move {
                    if let Err(e) = review.refresh() {
                        review.links = Err(tr(e).into());
                    }
                    review
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.cleanup = Some(review);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_cleanup(&mut self, mut review: Review, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || review.plan.items().is_empty() {
            return;
        }
        let Ok(rows) = &review.links else { return };
        let plan = &review.plan;
        let total = plan.items().len();
        let linked = !rows.is_empty();
        let single =
            (total == 1 && self.cleanup.is_none()).then(|| plan.items()[0].thumbnail_token());
        let mut text = format!(
            "{}\n{}",
            summary(plan),
            tr("原图、所有版本、文字索引和标签将被删除。手动保存的文件会保留。")
        );
        if linked {
            text.push_str(&format!(
                "\n{}\n{}",
                links::summary(rows),
                pick(
                    "继续删除会使这些待办的截图来源失效，待办本身保留。",
                    "These tasks will remain but their screenshot links will break.",
                    "繼續刪除會使這些待辦的截圖來源失效，待辦本身保留。"
                )
            ));
        }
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
            let result = if yes {
                cx.background_spawn(async move {
                    match review.refresh() {
                        Err(e) => Checked::Failed(e),
                        Ok(()) if review.changed => Checked::Review(review),
                        Ok(()) => Checked::Removed(review.plan.remove()),
                    }
                })
                .await
            } else {
                Checked::Cancelled
            };
            let _ =
                this.update(cx, |this, cx| {
                    this.busy = false;
                    match result {
                        Checked::Cancelled => {}
                        Checked::Review(review) => {
                            this.cleanup = Some(review);
                            this.refresh_pending = true;
                        }
                        Checked::Failed(e) => {
                            this.cleanup = None;
                            this.message = tr(e).into();
                            this.force_refresh = true;
                            this.refresh(false, cx);
                        }
                        Checked::Removed(removed) => {
                            this.cleanup = None;
                            if removed.len() == total {
                                this.message = if linked {
                                pick(
                                    "截图已删除。相关待办仍保留，原图引用已失效。",
                                    "Captures deleted. Linked tasks remain without their source.",
                                    "截圖已刪除。相關待辦仍保留，原圖引用已失效。",
                                )
                            } else { tr("已删除") }.into();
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
                                    tr("清理中断，部分记录可能正在编辑或已变化。请刷新核对。")
                                        .into();
                            }
                            if this.departing.is_none() && !removed.is_empty() {
                                this.forget_removed(&removed, cx);
                            }
                            this.force_refresh = true;
                            this.refresh(false, cx);
                        }
                    }
                    cx.notify();
                });
        })
        .detach();
        cx.notify();
    }
}

#[test]
fn a_changed_revision_task_state_or_lookup_error_invalidates_confirmation() {
    let link = CaptureLink {
        document: "A".into(),
        version: 1,
        task: 1,
        done: false,
        trash: false,
        title: None,
    };
    let before = Ok(vec![link.clone()]);
    assert!(same_links(&before, &before));
    for candidate in [
        CaptureLink {
            version: 2,
            ..link.clone()
        },
        CaptureLink {
            done: true,
            ..link.clone()
        },
        CaptureLink {
            trash: true,
            ..link.clone()
        },
        CaptureLink {
            task: 7,
            ..link.clone()
        },
    ] {
        assert!(!same_links(&before, &Ok(vec![candidate])));
    }
    assert!(!same_links(&before, &Ok(vec![])));
    let locked = Err("locked".into());
    assert!(!same_links(&before, &locked));
    assert!(!same_links(&locked, &locked));
}

#[test]
fn capacity_is_advisory_and_never_rounds_a_full_budget_up() {
    assert_eq!(excess(u64::MAX, 0), None);
    assert_eq!(excess(256 * MIB, 256), None);
    assert_eq!(excess(256 * MIB + 1, 256), Some(1));
}

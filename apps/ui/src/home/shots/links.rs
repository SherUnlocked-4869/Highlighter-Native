//! References are loaded only on explicit inspection or cleanup. Only the
//! inspector may ask for task titles, and dropping it forgets the entire result.
use super::*;
use highlighter_host::todo::ingress::{CaptureLink, capture_links};
use platform_win::{locale::pick, tr_format};

pub(super) struct Inspector {
    item: Item,
    titles: bool,
    data: Option<Lookup>,
    task: Option<gpui::Task<()>>,
    ticket: Arc<()>,
    page: usize,
}

enum Lookup {
    Stale,
    Failed(String),
    Found(Vec<CaptureLink>),
}

#[cfg(all(test, todo_view_tests))]
impl Inspector {
    /// Mount a completed result. Never start the gallery or task lookup.
    pub(super) fn synthetic(count: u64) -> Self {
        let item = Item::synthetic("linked", 80, 60);
        let records = (0..count)
            .map(|task| CaptureLink {
                document: item.document_id().to_owned(),
                task,
                version: item.version,
                done: task % 3 == 1,
                trash: task % 3 == 2,
                title: (task % 2 == 0).then(|| format!("Test task {task}")),
            })
            .collect();
        Self {
            item,
            titles: true,
            data: Some(Lookup::Found(records)),
            task: None,
            ticket: Arc::new(()),
            page: 0,
        }
    }
}

impl Lookup {
    fn read(
        mut current: impl FnMut() -> bool,
        load: impl FnOnce() -> Result<Vec<CaptureLink>, String>,
    ) -> Self {
        if !current() {
            return Self::Stale;
        }
        let result = load();
        if !current() {
            return Self::Stale;
        }
        match result {
            Ok(links) => Self::Found(links),
            Err(reason) => Self::Failed(reason),
        }
    }
}

pub(super) fn summary(links: &[CaptureLink]) -> String {
    let total = links.len();
    let trash = links.iter().filter(|v| v.trash).count();
    let done = links.iter().filter(|v| !v.trash && v.done).count();
    let open = total - done - trash;
    tr_format!(
        "待办关联 {total} 项，未完成 {open} · 已完成 {done} · 回收站 {trash}",
        "{total} linked tasks, {open} open · {done} completed · {trash} in trash",
        "待辦關聯 {total} 項，未完成 {open} · 已完成 {done} · 回收站 {trash}"
    )
}

pub(super) fn affected<'a>(links: &'a [CaptureLink], doc: &str) -> &'a [CaptureLink] {
    let start = links.partition_point(|v| v.document.as_str() < doc);
    let end = links.partition_point(|v| v.document.as_str() <= doc);
    &links[start..end]
}

pub(super) fn failure(reason: &str) -> String {
    let reason = platform_win::locale::tr_error(reason);
    tr_format!(
        "待办关联未核实。{reason}",
        "Task links could not be checked. {reason}",
        "待辦關聯未核實。{reason}"
    )
}

impl Gallery {
    pub(super) fn inspect_links(
        &mut self,
        item: Item,
        titles: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.thumbs.pause();
        w.focus(&self.focus, cx);
        let snapshot = item.clone();
        let ticket = Arc::new(());
        let request = ticket.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    Lookup::read(
                        || snapshot.references_current(),
                        || capture_links(std::slice::from_ref(&snapshot), titles),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Even a reply for the same item is obsolete if titles were
                // hidden in the meantime or the inspector was reopened.
                if let Some(view) = &mut this.linked
                    && Arc::ptr_eq(&request, &view.ticket)
                {
                    view.data = Some(result);
                    view.task = None;
                    cx.notify();
                }
            });
        });
        self.linked = Some(Inspector {
            item,
            titles,
            data: None,
            task: Some(task),
            ticket,
            page: 0,
        });
        cx.notify();
    }

    pub(super) fn leave_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.linked = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn links_panel(&self, view: &Inspector, cx: &Context<Self>) -> Div {
        const GROUP: usize = 20;
        let close_ticket = view.ticket.clone();
        let page = view.page;
        let mut body = div()
            // Groups are independent lists. A retained scroll offset would
            // silently hide the first tasks of every subsequent group.
            .id(("linked-list", page))
            .debug_selector(|| format!("linked-list-{page}"))
            .p_3()
            .rounded(general::edge(10.))
            .border_1()
            .border_color(gpui::rgb(general::colors().divider))
            .bg(gpui::rgb(general::colors().surface))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut buttons =
            div().flex().flex_wrap().gap_2().items_center().child(
                control("links-close", "返回", false).on_click(cx.listener(
                    move |this, e: &gpui::ClickEvent, w, cx| {
                        if this.linked.as_ref().is_some_and(|s| {
                            current_click(e.click_count(), &close_ticket, &s.ticket)
                        }) {
                            this.leave_links(w, cx);
                        }
                    },
                )),
            );
        match &view.data {
            None => {
                body = body.child(note(pick(
                    "正在核对待办…",
                    "Checking tasks…",
                    "正在核對待辦…",
                )))
            }
            Some(Lookup::Stale) => {
                body = body.child(
                    note(pick(
                        "截图版本已变化或无法读取。请返回并刷新列表，再选择要核对的截图。",
                        "The capture has changed or is unavailable. Refresh the list and select the capture again.",
                        "截圖版本已變更或無法讀取。請返回並重新整理清單，再選擇要核對的截圖。",
                    ))
                    .text_color(gpui::rgb(general::colors().danger)),
                );
            }
            Some(Lookup::Failed(reason)) => {
                body = body
                    .child(note(failure(reason)).text_color(gpui::rgb(general::colors().danger)))
            }
            Some(Lookup::Found(all)) => {
                body = body.child(
                    div()
                        .debug_selector(|| "linked-summary".into())
                        .py_2()
                        .child(summary(all)),
                );
                for v in 0..view.item.version_count() {
                    let Some(version) = view.item.version_at(v) else {
                        continue;
                    };
                    let n = all.iter().filter(|l| l.version == version).count();
                    if n > 0 {
                        body = body.child(note(tr_format!(
                            "v{version} · {n} 项引用",
                            "v{version} · {n} references",
                            "v{version} · {n} 項引用"
                        )));
                    }
                }
                if !all.is_empty() {
                    let titles = !view.titles;
                    let ticket = view.ticket.clone();
                    buttons = buttons.child(
                        control(
                            "links-titles",
                            if titles {
                                pick("展开标题", "Show titles", "展開標題")
                            } else {
                                pick("收起标题", "Hide titles", "收起標題")
                            },
                            false,
                        )
                        .on_click(cx.listener(
                            move |this, e: &gpui::ClickEvent, w, cx| {
                                if let Some(s) = &this.linked
                                    && current_click(e.click_count(), &ticket, &s.ticket)
                                {
                                    this.inspect_links(s.item.clone(), titles, w, cx);
                                }
                            },
                        )),
                    );
                }
                if view.titles {
                    for link in all.iter().skip(view.page * GROUP).take(GROUP) {
                        let state = if link.trash {
                            tr("回收站")
                        } else if link.done {
                            tr("已完成")
                        } else {
                            tr("未完成")
                        };
                        let title = link
                            .title
                            .as_deref()
                            .unwrap_or_else(|| pick("标题已隐藏", "Title hidden", "標題已隱藏"));
                        body = body.child(
                            div()
                                .py_2()
                                .border_b_1()
                                .border_color(gpui::rgb(general::colors().divider))
                                .child(note(format!("v{} · {state}", link.version)))
                                .child(div().child(title.to_owned())),
                        );
                    }
                    let groups = all.len().div_ceil(GROUP);
                    if groups > 1 {
                        for (id, text, step, enabled) in [
                            ("links-prev", "上一组", -1isize, view.page > 0),
                            ("links-next", "下一组", 1, view.page + 1 < groups),
                        ] {
                            let ticket = view.ticket.clone();
                            let next = page.saturating_add_signed(step).min(groups - 1);
                            let change = cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                if let Some(s) = &mut this.linked
                                    && s.page == page
                                    && current_click(e.click_count(), &ticket, &s.ticket)
                                {
                                    s.page = next;
                                    // The button becomes disabled at the end of the list.
                                    if next == 0 || next + 1 == groups {
                                        w.focus(&this.focus, cx);
                                    }
                                    cx.notify();
                                }
                            });
                            buttons = buttons.child(
                                action_button(id, tr(text).into(), false, enabled)
                                    .when(enabled, |b| b.on_click(change)),
                            );
                        }
                        buttons = buttons.child(note(format!("{} / {groups}", view.page + 1)));
                    }
                }
            }
        }
        if let Some(data) = &view.data {
            let ticket = view.ticket.clone();
            let stale = matches!(data, Lookup::Stale);
            let label = if stale {
                pick(
                    "返回并刷新列表",
                    "Back and refresh list",
                    "返回並重新整理清單",
                )
            } else {
                "刷新"
            };
            buttons = buttons.child(control("links-refresh", label, false).on_click(cx.listener(
                move |this, e: &gpui::ClickEvent, w, cx| {
                    if let Some(s) = &this.linked
                        && current_click(e.click_count(), &ticket, &s.ticket)
                    {
                        if stale {
                            // Refreshing a frozen snapshot cannot discover a new version.
                            // Drop the inspector before refreshing, and let the user reselect.
                            this.linked = None;
                            this.force_refresh = true;
                            this.refresh_pending = true;
                            this.refresh(false, cx);
                            w.focus(&this.focus, cx);
                            cx.notify();
                        } else {
                            this.inspect_links(s.item.clone(), s.titles, w, cx);
                        }
                    }
                },
            )));
        }
        div().flex_1().min_h_0().flex().flex_col().gap_2().track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(div().child(format!("{} · {}",pick("相关待办","Linked tasks","相關待辦"),view.item.date)))
            .child(note(pick("仅核对已保存的待办与现存版本。未保存的草稿和已失效的引用不计入。","Only saved tasks pointing to existing versions count. Drafts and expired links are excluded.","僅核對已儲存的待辦與現存版本。未儲存的草稿和已失效的引用不計入。")))
            .child(body).child(buttons)
    }
}

#[test]
fn changed_capture_requires_a_new_listing_before_or_after_task_lookup() {
    let before = Lookup::read(|| false, || panic!("stale captures must not read tasks"));
    assert!(matches!(before, Lookup::Stale));
    let mut checks = [true, false].into_iter();
    let after = Lookup::read(|| checks.next().unwrap(), || Ok(Vec::new()));
    assert!(matches!(after, Lookup::Stale));
}

#[test]
fn task_errors_allow_retry_without_replacing_a_current_capture() {
    let failed = Lookup::read(|| true, || Err("busy".to_owned()));
    assert!(matches!(failed, Lookup::Failed(reason) if reason == "busy"));
    let retried = Lookup::read(|| true, || Ok(Vec::new()));
    assert!(matches!(retried, Lookup::Found(links) if links.is_empty()));
}

#[test]
fn reverse_lookup_distinguishes_revision_groups_and_trash() {
    let records = [
        ("A", 1, false, false),
        ("A", 2, true, false),
        ("A", 2, true, true),
        ("B", 1, false, true),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (doc, version, done, trash))| CaptureLink {
        document: doc.into(),
        task: i as u64,
        version,
        done,
        trash,
        title: None,
    })
    .collect::<Vec<_>>();
    assert_eq!(affected(&records, "A"), &records[..3]);
    assert_eq!(affected(&records, "B"), &records[3..]);
    assert!(affected(&records, "A1").is_empty());
    assert!(affected(&records, "C").is_empty());
    assert!(!summary(&records).contains("0"));
}

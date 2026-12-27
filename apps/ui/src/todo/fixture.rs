//! Run with tools/test-todo-ui.ps1. No native window or user store is opened.
//! The clipboard belongs to GPUI TestPlatform. Worker and UI callbacks share
//! the same in-memory snapshot, so this suite runs with one test thread.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::sync::{LazyLock, Mutex};
static LOCAL: LazyLock<Mutex<Board>> = LazyLock::new(|| Mutex::new(Board::default()));
static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
mod agenda;
mod alarms;
pub(super) mod analysis;
mod completed;
mod desktop;
mod files;
mod graph;
mod lists;
mod picker;
mod queries;
mod repetition;
mod smart;
mod stars;
mod trends;
pub(super) fn save_from(base: &Board, b: &mut Board) -> Result<Board, String> {
    if FAIL.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("模拟保存失败".into());
    }
    let mut disk = LOCAL.lock().unwrap();
    if !disk.same_content(base) {
        return Err("版本冲突".into());
    }
    let prev = disk.clone();
    b.revision = disk.revision + 1;
    *disk = b.clone();
    Ok(prev)
}
pub(super) fn load() -> Result<Board, String> {
    Ok(LOCAL.lock().unwrap().clone())
}
fn fixture() {
    FAIL.store(false, std::sync::atomic::Ordering::Relaxed);
    let at = now();
    let mut b = Board::default();
    let list = b.add_list("本地合成", 3).unwrap();
    let root = b
        .add(Task {
            title: "准备材料".into(),
            list,
            due: Some(at + 5),
            plan: Some(day(at)),
            ..Task::default()
        })
        .unwrap();
    b.add(Task {
        title: "核对订单".into(),
        list,
        notes: "不能先做".into(),
        due: Some(at - 70),
        deps: vec![root],
        remind: Some(at - 1),
        notified: Some(at - 1),
        ..Task::default()
    })
    .unwrap();
    b.add(Task {
        title: "待录入".into(),
        ..Task::default()
    })
    .unwrap();
    *LOCAL.lock().unwrap() = b;
}
fn panel(app: &mut TestAppContext, surface: Surface) -> (Entity<Page>, &mut VisualTestContext) {
    app.update(|cx| input::bind(cx));
    if surface == Surface::Main {
        let (frame, cx) = app.add_window_view(|w, cx| {
            let page = cx.new(|cx| Page::new(w, cx));
            page.update(cx, |p, cx| p.activate(w, cx));
            cx.subscribe(&page, |_, _, _: &Event, cx| cx.notify())
                .detach();
            Frame(page)
        });
        cx.run_until_parked();
        let page = cx.update(|_, cx| frame.read(cx).0.clone());
        (page, cx)
    } else {
        let (page, cx) = app.add_window_view(move |w, cx| Page::create(surface, None, w, cx));
        cx.run_until_parked();
        (page, cx)
    }
}
fn click(cx: &mut VisualTestContext, label: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(label)
        .unwrap_or_else(|| panic!("missing {label}"));

    assert!(f32::from(b.size.height) > 3. && f32::from(b.size.width) > 3.);
    cx.simulate_click(b.center(), Default::default());
    cx.run_until_parked();
}
#[test]
fn workbench() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids.len(), 2));
    click(cx, "准备材料");
    cx.update(|_, cx| assert_eq!(page.read(cx).selected, Some(2)));
    click(cx, "完成任务 · 准备材料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.board.get(2).unwrap().done.is_some());
        assert!(p.rows.ids.contains(&3));
        assert_eq!(p.selected, Some(3));
    });
    click(cx, "撤销");
    cx.update(|_, cx| assert!(!page.read(cx).rows.ids.contains(&3)));
    click(cx, "新建待办");
    cx.simulate_input("明天下午三点交稿");
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.form.title.focus_handle(cx).is_focused(w));
        assert_eq!(p.form.title.read(cx).query(), "明天下午三点交稿");
    });
    FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_some());
        assert_eq!(p.dialog, Some(Dialog::Compose));
        assert_eq!(p.form.title.read(cx).query(), "明天下午三点交稿");
    });
    FAIL.store(false, std::sync::atomic::Ordering::Relaxed);
    click(cx, "创建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.dialog.is_none());
        assert!(p.board.tasks.iter().any(|t| t.title == "交稿"));
    });
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input("不存在的");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids.len(), 0));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!page.read(cx).rows.ids.is_empty()));
    for (width, height) in [
        (680., 450.),
        (800., 500.),
        (948., 620.),
        (1024., 730.),
        (1440., 920.),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(2, w, cx)));
        cx.run_until_parked();
        let b = cx
            .debug_bounds("task-detail-scroll")
            .expect("task inspector");

        assert!(f32::from(b.size.height) > 100.);
        assert!(f32::from(b.size.width) > 235.);
        for dialog in [
            Dialog::Compose,
            Dialog::Edit(2),
            Dialog::List(1),
            Dialog::Trash(2),
            Dialog::Relation(2),
            Dialog::When(DateSlot::Due(2)),
            Dialog::Repeat(2),
            Dialog::Steps(2),
            Dialog::Review,
            Dialog::Templates,
            Dialog::Alerts,
        ] {
            cx.update(|w, cx| {
                page.update(cx, |p, cx| {
                    p.alert_ids = vec![3];
                    p.open_dialog(dialog, w, cx);
                })
            });
            cx.run_until_parked();
            let selector = if matches!(dialog, Dialog::When(_)) {
                assert!(cx.debug_bounds("todo-dialog-body").is_none());
                "date-picker"
            } else {
                "todo-dialog-body"
            };
            let b = cx.debug_bounds(selector).expect("dialog or picker");

            assert!(f32::from(b.size.width) > 260.);
            assert!(f32::from(b.size.height) > 14.);
            assert!(f32::from(b.bottom()) <= height);
            if width == 800. {
                cx.update(|w, cx| w.focus(&page.read(cx).dialog_first.clone(), cx));
                cx.simulate_keystrokes("shift-tab");
                cx.run_until_parked();
                cx.update(|w, cx| {
                    assert!(page.read(cx).dialog_last.is_focused(w), "{dialog:?} last")
                });
                cx.simulate_keystrokes("tab");
                cx.run_until_parked();
                cx.update(|w, cx| {
                    assert!(page.read(cx).dialog_first.is_focused(w), "{dialog:?} first")
                });
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
    }
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.begin_import(
                runtime::Transfer {
                    text: "一\n二\n三".into(),
                    source: "截图识字".into(),
                    ..Default::default()
                },
                w,
                cx,
            );
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(page.read(cx).editor.is_none()));
}
#[test]
fn widget_and_quick() {
    fixture();
    for surface in [Surface::Widget, Surface::Quick(0)] {
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, surface);
        let widget = surface == Surface::Widget;
        cx.simulate_resize(if widget {
            size(px(300.), px(224.))
        } else {
            size(px(490.), px(399.))
        });
        cx.run_until_parked();
        if widget {
            click(cx, "完成任务 · 准备材料");
            cx.update(|_, cx| assert!(page.read(cx).board.get(2).unwrap().done.is_some()));
            assert!(cx.debug_bounds("重新打开 · 准备材料").is_none());
            cx.simulate_keystrokes("n");
            cx.simulate_input("小窗录入");
            cx.simulate_keystrokes("enter");
            cx.update(|_, cx| {
                assert!(
                    page.read(cx)
                        .board
                        .tasks
                        .iter()
                        .any(|t| t.title == "小窗录入")
                )
            });
        } else {
            cx.simulate_input("快记测试");
            click(cx, "保存并继续");
            cx.update(|w, cx| {
                let p = page.read(cx);
                assert_eq!(p.dialog, Some(Dialog::Compose));
                assert!(p.form.title.focus_handle(cx).is_focused(w));
                assert_eq!(p.form.title.read(cx).query(), "");
                assert!(p.board.tasks.iter().any(|t| t.title == "快记测试"));
            });
        }
    }
}

#[test]
fn guards_and_refresh() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.begin_import(
                runtime::Transfer {
                    text: "不会保存\n第二行".into(),
                    source: "示例".into(),
                    ..Default::default()
                },
                w,
                cx,
            );
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| page.update(cx, |p, cx| assert!(!p.can_leave(Leave::Close, w, cx))));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.discard.is_some() && p.editor.is_some() && p.keep_focus.is_focused(w));
        assert_eq!(p.board.tasks.len(), 3);
    });
    cx.simulate_keystrokes("tab");
    cx.update(|w, cx| assert!(page.read(cx).drop_focus.is_focused(w)));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(page.read(cx).discard.is_none() && page.read(cx).editor.is_some()));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(page.read(cx).editor.is_none()));
    click(cx, "完成任务 · 准备材料");
    cx.update(|_, cx| assert!(page.read(cx).undo.is_some()));
    let reload = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| page.update(cx, |p, cx| p.load(w, cx)));
        cx.run_until_parked();
    };
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.revision += 1;
        disk.get_mut(3).unwrap().notified = None;
    }
    reload(cx);
    cx.update(|_, cx| assert!(page.read(cx).undo.is_some()));
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.revision += 1;
        disk.get_mut(3).unwrap().title = "外部改动".into();
    }
    reload(cx);
    cx.update(|_, cx| assert!(page.read(cx).undo.is_none()));
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            let key = p.board.group(3, p.view, p.sort, p.at);
            p.rows.folded.insert(timeline::Group::Primary(key));
            p.refresh(false, cx);
            assert_ne!(p.rows.next(None, true), Some(3));
            p.open_task(3, w, cx);
            assert_eq!(p.rows.next(None, true), Some(3));
        })
    });
}

fn paste(cx: &mut VisualTestContext, text: &str) {
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned())));
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
}
#[test]
fn compact_filter_reaches_the_last_tag_and_drops_the_index_when_closed() {
    fixture();
    {
        let mut disk = LOCAL.lock().unwrap();
        for i in 0..50 {
            disk.add(Task {
                title: format!("标签记录 {i}"),
                tags: (0..20).map(|j| format!("分类{:03}", i * 20 + j)).collect(),
                ..Task::default()
            })
            .unwrap();
        }
        disk.get_mut(2).unwrap().tags = vec!["分类000".into()];
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("筛选").is_none());
    click(cx, "标签");
    assert!(cx.debug_bounds("所有标签").is_some());
    assert!(cx.debug_bounds("#分类999").is_none());
    let position = cx.debug_bounds("filter-panel").unwrap().center();
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-40000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let last = cx.debug_bounds("#分类999").unwrap();
    assert!(f32::from(last.bottom()) < 450.);
    click(cx, "#分类999");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.menu_tags.is_none());
        assert_eq!(p.filter.tag, "分类999");
        assert_eq!(p.rows.ids.len(), 1);
        assert_eq!(p.board.get(p.rows.ids[0]).unwrap().title, "标签记录 49");
    });
    click(cx, "清除筛选");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids.len(), 52));
}

#[test]
fn tag_and_sort_use_the_shared_keyboard_menu_without_reflow() {
    fixture();
    LOCAL.lock().unwrap().get_mut(2).unwrap().tags =
        (0..16).map(|i| format!("Tag{i:02}")).collect();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    let before = cx.debug_bounds("todo-task-area").unwrap();
    click(cx, "标签");
    let panel = cx.debug_bounds("filter-panel").unwrap();
    cx.simulate_input("#tag15");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("filter-panel").unwrap(), panel);
    assert_eq!(cx.debug_bounds("todo-task-area").unwrap(), before);
    assert!(cx.debug_bounds("#Tag15").is_some());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.tag, "Tag15");
        assert!(p.menu_tags.is_none() && p.form.list_picker.trigger_focused(w));
    });
    click(cx, "排序");
    cx.simulate_keystrokes("down escape");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.sort, Sort::Due);
        assert!(p.form.list_picker.trigger_focused(w));
    });
    cx.simulate_keystrokes("down end enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).sort, Sort::Manual));
    click(cx, "标签");
    cx.simulate_click(gpui::point(px(4.), px(10.)), Default::default());
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.form.list_picker.trigger_focused(w) && !p.form.list_picker.is_open());
        assert!(p.menu_tags.is_none());
        assert_eq!(p.filter.tag, "Tag15");
    });
}

#[test]
fn review_scrolls_through_every_exported_task_and_resets_for_a_new_range() {
    fixture();
    let at = now();
    {
        let mut disk = LOCAL.lock().unwrap();
        for i in 0..120 {
            let id = disk
                .add(Task {
                    title: format!("归档记录 {i}"),
                    ..Task::default()
                })
                .unwrap();
            disk.get_mut(id).unwrap().done = Some(at - 1440);
        }
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    cx.run_until_parked();
    click(cx, "更多操作");
    click(cx, "回顾与导出");
    assert!(cx.debug_bounds("review-row-0").is_some());
    assert!(cx.debug_bounds("review-row-120").is_none());
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            let today = day(p.at);
            let ids = p.board.review_ids(today - 6, today, p.at, None);
            let rows = p.board.review_rows(today - 6, today, p.at, None);
            assert!(rows.iter().any(|&row| row == (3, "已逾期，仍在等待")));
            assert_eq!(ids, rows.iter().map(|r| r.0).collect::<Vec<_>>());
            assert!(ids.len() > 120);
            let preview = p.form.review.as_ref().unwrap();
            preview
                .scroll
                .scroll_to_item(120, gpui::ScrollStrategy::Nearest);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("review-row-120").is_some());
    click(cx, "今天");
    assert!(cx.debug_bounds("review-row-0").is_some());
    assert!(cx.debug_bounds("review-row-120").is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(page.read(cx).form.review.is_none()));
}
#[test]
fn tag_field_in_create_merges_recognized_tags_and_resets_between_tasks() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1024.), px(730.)));
    click(cx, "新建待办");
    cx.simulate_input("核对计划 #工作");
    cx.run_until_parked();
    let tags = cx.debug_bounds("compose-tags").unwrap();
    cx.simulate_click(
        gpui::point(tags.center().x, tags.bottom() - px(15.)),
        Default::default(),
    );
    cx.simulate_input("工作，复查 #重要，复查");
    click(cx, "保存并继续");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p
            .board
            .tasks
            .iter()
            .find(|t| t.title == "核对计划")
            .unwrap();
        assert_eq!(t.tags, ["工作", "复查", "重要"]);
        assert_eq!(p.form.extra.read(cx).query(), "");
    });
    cx.simulate_input("单独录入");
    click(cx, "创建待办");
    cx.update(|_, cx| assert!(page.read(cx).board.tasks[0].tags.is_empty()));
}

#[test]
fn compose_relations_are_searchable_cancellable_and_reset_on_continue() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1024.), px(730.)));
    click(cx, "新建待办");
    cx.simulate_input("寄出样品");
    cx.update(|w, cx| input::sync_text(&page.read(cx).form.notes.clone(), "检查地址", w, cx));
    click(cx, "添加关系");
    cx.simulate_input("核对");
    click(cx, "核对订单");
    click(cx, "确定");
    click(cx, "添加关系");
    click(cx, "待录入");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Compose));
        assert_eq!(p.form.related, vec![3]);
        assert_eq!(p.form.title.read(cx).query(), "寄出样品");
        assert_eq!(p.form.notes.read(cx).query(), "检查地址");
        assert!(p.form.date.read(cx).query().is_empty());
    });
    click(cx, "添加关系");
    click(cx, "待录入");
    click(cx, "确定");
    click(cx, "保存并继续");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = &p.board.tasks[0];
        assert_eq!(t.deps, vec![3, 4]);
        assert_eq!(t.title, "寄出样品");
        assert!(!p.board.ready(t.id, now()));
        assert!(p.form.related.is_empty() && p.form.relation_draft.is_none());
    });
    cx.simulate_input("另一项");
    click(cx, "创建待办");
    assert!(load().unwrap().tasks[0].deps.is_empty());
}

#[test]
fn review_keyboard_and_continuation() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Quick(0));
    cx.simulate_resize(size(px(490.), px(399.)));
    cx.run_until_parked();
    paste(cx, "记录一\r\n记录二\r\n记录三");
    cx.run_until_parked();
    let bottom = cx.debug_bounds("todo-dialog-body").unwrap().bottom();
    for selector in ["加入今天", "标星", "compose-tags", "添加关系"] {
        assert!(
            cx.debug_bounds(selector).unwrap().bottom() <= bottom,
            "{selector}"
        );
    }
    click(cx, "添加关系");
    click(cx, "准备材料");
    click(cx, "确定");
    click(cx, "加入今天");
    click(cx, "标星");
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert_eq!(p.form.title.read(cx).query(), "记录一\n记录二\n记录三");
            input::sync_text(&p.form.notes, "通用说明", w, cx);
            input::sync_text(&p.form.extra, "转入，工作 #工作", w, cx);
            p.form.due = editor::Deadline::Chosen(parse_time("2030-05-15", true).unwrap());
            p.form.list = 1;
            w.focus(&p.form.title.focus_handle(cx), cx);
        })
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let current_focus = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| w.focused(cx).expect("focused import control"))
    };
    let text_control = current_focus(cx);
    cx.simulate_keystrokes("shift-tab");
    let close_control = current_focus(cx);
    assert_ne!(text_control, close_control);
    cx.simulate_keystrokes("shift-tab");
    let submit_control = current_focus(cx);
    assert_ne!(close_control, submit_control);
    assert_ne!(text_control, submit_control);
    cx.simulate_keystrokes("tab");
    assert_eq!(current_focus(cx), close_control);
    cx.simulate_keystrokes("tab");
    assert_eq!(current_focus(cx), text_control);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.editor.is_none() && p.form.title.focus_handle(cx).is_focused(w));
        assert_eq!(p.form.title.read(cx).query(), "记录一\n记录二\n记录三");
        assert_eq!(p.form.notes.read(cx).query(), "通用说明");
        assert_eq!(p.board.tasks.len(), 3);
    });
    click(cx, "整理后创建");
    click(cx, "按顺序做");
    click(cx, "创建 3 项");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.board.tasks.len(), 6);
        assert!(p.standalone_success);
        for t in p.board.tasks.iter().take(3) {
            assert!(t.star && t.list == 1 && t.notes == "通用说明");
            assert_eq!(t.tags, ["转入", "工作"]);
            assert_eq!(t.plan, Some(day(now())));
            assert_eq!(t.due, parse_time("2030-05-15", true).unwrap());
            assert_eq!(
                t.deps,
                if t.title == "记录一" {
                    vec![2]
                } else {
                    vec![t.id - 1]
                }
            );
        }
    });
    click(cx, "撤销本次转入");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.tasks.len(), 3));
    click(cx, "继续快记");
    cx.update(|w, cx| assert!(page.read(cx).form.title.focus_handle(cx).is_focused(w)));
}
#[test]
fn chain_from_review_through_due_today_undo_and_reopen() {
    fixture();
    *LOCAL.lock().unwrap() = Board::default();
    {
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, Surface::Main);
        cx.simulate_resize(size(px(1280.), px(860.)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            page.update(cx, |p, cx| {
                p.begin_import(
                    runtime::Transfer {
                        text: "复现问题\r\n修改代码\r\n回归验证".into(),
                        source: "剪贴板".into(),
                        ..Default::default()
                    },
                    w,
                    cx,
                );
            });
        });
        click(cx, "按顺序做");
        click(cx, "创建 3 项");
        assert!(cx.debug_bounds("完成任务 · 复现问题").is_some());
        click(cx, "全部 3");
        click(cx, "回归验证");
        click(cx, "截止时间");
        click(cx, "今天");
        click(cx, "确定");
        click(cx, "今天 1");
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert_eq!(p.rows.ids, [3]);
            assert_eq!(p.board.waiting(3, p.at), "等待「修改代码」");
        });
        click(cx, "接下来 1");
        for (action, next) in [
            ("完成任务 · 复现问题", 2),
            ("撤销", 1),
            ("完成任务 · 复现问题", 2),
        ] {
            click(cx, action);
            cx.update(|_, cx| {
                let p = page.read(cx);
                assert_eq!(p.rows.ids, [next]);
                assert!(p.board.today(3, p.at));
                assert!(!p.board.ready(3, p.at));
            });
        }
    }
    // The input and the entire first GPUI context are gone. The reopened
    // window can only use the saved board in the isolated repository.
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.ids, [2]);
        assert_eq!(p.board.get(2).unwrap().title, "修改代码");
        assert_eq!(p.board.get(3).unwrap().deps, [2]);
    });
    click(cx, "完成任务 · 修改代码");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids, [3]));
}

#[test]
fn inline_paste() {
    for surface in [Surface::Main, Surface::Widget] {
        fixture();
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, surface);
        let mini = surface == Surface::Widget;
        cx.simulate_resize(if mini {
            size(px(300.), px(224.))
        } else {
            size(px(1000.), px(710.))
        });
        cx.run_until_parked();
        cx.update(|w, cx| w.focus(&page.read(cx).inline.focus_handle(cx), cx));
        paste(cx, "准备材料二\r\n检查\r\n完成");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| assert!(page.read(cx).editor.is_some()));
        let save = cx.debug_bounds("创建 1 项").unwrap();

        if mini {
            assert!(f32::from(save.right()) <= 300. && f32::from(save.bottom()) <= 224.);
        } else {
            click(cx, "逐行拆分");
        }
        cx.simulate_keystrokes("ctrl-enter");
        cx.run_until_parked();
        cx.update(|w, cx| {
            let p = page.read(cx);
            assert!(p.editor.is_none());
            assert!(p.inline.focus_handle(cx).is_focused(w));
            assert!(p.inline.read(cx).query().is_empty());
            assert_eq!(p.board.tasks.len(), if mini { 4 } else { 6 });
            if mini {
                assert_eq!(p.board.tasks.first().unwrap().notes, "检查\n完成");
            }
        });
        click(cx, "撤销");
        cx.update(|_, cx| assert_eq!(page.read(cx).board.tasks.len(), 3));
    }
}

#[test]
fn idle_capture_and_snooze() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    let started = now();
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.at = started - 32;
            w.focus(&p.inline.focus_handle(cx), cx);
        })
    });
    cx.simulate_input("10分钟后提醒我喝水");
    cx.run_until_parked();
    let preview = cx.update(|_, cx| {
        let p = page.read(cx);
        p.inline_preview
            .current(p.inline.read(cx).query())
            .unwrap()
            .remind
            .unwrap()
    });
    assert!((started + 10..=now() + 10).contains(&preview));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert_eq!(p.board.tasks.first().unwrap().remind, Some(preview));
            p.open_request(vec![3], true, w, cx);
        })
    });
    cx.run_until_parked();
    click(cx, "10 分钟后提醒");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.dialog.is_none());
        let task = p.board.get(3).unwrap();
        assert!((started + 10..=now() + 10).contains(&task.remind.unwrap()));
        assert!(task.notified.is_none());
        assert!(task.snoozed_from.is_some());
    });
    click(cx, "撤销");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(3).unwrap();
        assert!(t.snoozed_from.is_none() && t.notified == t.remind);
    });
}

// Match the title bar, nav breakpoints and padding without creating Home,
// which would load actual Windows settings and contact the tray host.
struct Frame(Entity<Page>);
impl Render for Frame {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width);
        let rail = home::workspace_rail(width);
        column()
            .size_full()
            .capture_key_down(cx.listener(|frame, e, w, cx| {
                if !frame.0.read(cx).child_keys()
                    && frame.0.update(cx, |page, cx| page.handle_key(e, w, cx))
                {
                    cx.stop_propagation();
                }
            }))
            .child(div().h(px(52.)).flex_none())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .pb(px(6.))
                    .when(rail > 0., |d| {
                        d.child(
                            column()
                                .id("synthetic-nav")
                                .h_full()
                                .w(px(rail))
                                .flex_none()
                                .overflow_y_scroll()
                                .child(div().h(px(306.)).flex_none()),
                        )
                    })
                    .child(
                        column()
                            .flex_1()
                            .h_full()
                            .mr(px(6.))
                            .when(rail == 0., |d| d.ml(px(6.)))
                            .border_1()
                            .overflow_hidden()
                            .child(
                                column()
                                    .id("synthetic-page")
                                    .flex_1()
                                    .w_full()
                                    .max_w(px(1320.))
                                    .mx_auto()
                                    .overflow_hidden()
                                    .px(px(if width < 800. { 16. } else { 20. }))
                                    .child(column().flex_1().child(self.0.clone())),
                            ),
                    ),
            )
    }
}

#[test]
fn toolbar_menus_follow_their_buttons_including_saved_filters() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    for (width, height) in [
        (680., 450.),
        (799., 480.),
        (960., 620.),
        (1392., 1024.),
        (2000., 1100.),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        for label in ["排序", "更多操作", "转为待办"] {
            let b = cx.debug_bounds(label).unwrap();
            click(cx, label);
            let selector = if label == "排序" { "filter-panel" } else { "todo-menu-panel" };
            let panel = cx.debug_bounds(selector).unwrap();
            let offset = if label == "转为待办" {
                panel.right() - b.right()
            } else {
                panel.left() - b.left()
            };
            assert!(
                f32::from(offset).abs() < 1.1,
                "{width} {label} {b:?} {panel:?}"
            );
            assert!(
                f32::from(panel.top() - b.bottom() - px(4.)).abs() < 1.1,
                "{width} {label} {b:?} {panel:?}"
            );
            assert!(panel.right() <= px(width - 5.) && panel.bottom() <= px(height - 5.));
            if label == "更多操作" && width >= 960. {
                click(cx, "常用筛选");
                let saved = cx.debug_bounds("todo-menu-panel").unwrap();
                assert_eq!(saved.origin, panel.origin);
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            cx.update(|_, cx| assert_eq!(page.read(cx).menu, None, "{width} {label}"));
            assert!(
                cx.debug_bounds(selector).is_none(),
                "{width} {label}"
            );
        }
    }
}

#[test]
fn content_box_and_lists() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    for (width, height) in [
        (680., 450.),
        (799., 480.),
        (800., 450.),
        (959., 660.),
        (960., 620.),
        (1024., 670.),
        (1280., 840.),
        (2000., 1100.),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        let rail = home::workspace_rail(width);
        let navigation = cx.debug_bounds("todo-local-navigation").unwrap();
        let task_area = cx.debug_bounds("todo-task-area").unwrap();
        assert!(navigation.left() >= px(rail) && navigation.right() < task_area.left());
        for selector in ["新建清单", "本地合成", "未分类 1", "接下来 2"] {
            let b = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            assert!(
                navigation.contains(&b.center()),
                "{selector} {width} {b:?} {navigation:?}"
            );
        }
        for label in ["新建待办", "更多操作", "添加", "今日完成"] {
            let b = cx
                .debug_bounds(label)
                .unwrap_or_else(|| panic!("missing {label} at {width}"));
            assert!(
                f32::from(b.left()) > rail && f32::from(b.right()) <= width - 6.,
                "{width} {label} {b:?}"
            );
            assert!(
                f32::from(b.top()) > 51. && f32::from(b.bottom()) <= height - 6.,
                "{width} {label} {b:?}"
            );
        }
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(2, w, cx)));
        cx.run_until_parked();
        let detail = cx.debug_bounds("task-detail-scroll").expect("detail");

        assert!(f32::from(detail.size.width) > 230. && f32::from(detail.size.height) > 110.);
        assert!(cx.debug_bounds("created-at").is_some());
        click(cx, "新建待办");
        let b = cx.debug_bounds("创建待办").unwrap();
        assert!(f32::from(b.bottom()) < height - 6.);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
    click(cx, "新建清单");
    cx.simulate_input("我的新清单");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.board.lists.len(), 2);
        assert_eq!(
            p.filter.list,
            p.board
                .lists
                .iter()
                .find(|l| l.name == "我的新清单")
                .map(|l| l.id)
        );
    });
    click(cx, "本地合成");
    cx.update(|_, cx| assert_eq!(page.read(cx).filter.list, Some(1)));
    click(cx, "准备材料");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).selected, Some(2)));
}

#[test]
fn delayed_open_does_not_steal_draft_or_drop_notices() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_keystrokes("n");
    cx.simulate_input("正在编辑");
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.open_request(vec![3], true, w, cx);
            p.open_request(vec![4], false, w, cx);
            p.open_request(vec![3, 88], true, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Compose));
        assert!(p.form.title.focus_handle(cx).is_focused(w));
        assert_eq!(p.form.title.read(cx).query(), "正在编辑");
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Alerts));
        assert_eq!(p.alert_ids, vec![3]);
        assert_eq!(p.selected, Some(3));
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).selected, Some(4)));
}
#[test]
fn bulk_blocked_then_move_and_undo() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.run_until_parked();
    click(cx, "全部 3");
    click(cx, "更多操作");
    click(cx, "多选任务");
    click(cx, "全选");
    click(cx, "批量整理");
    click(cx, "全部完成");
    click(cx, "确认改动");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_some());
        assert_eq!(p.checked.len(), 3);
        assert!(p.board.tasks.iter().all(|t| t.done.is_none()));
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    click(cx, "批量整理");
    click(cx, "移动到清单");
    click(cx, "本地合成");
    click(cx, "确认改动");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.board.tasks.iter().all(|t| t.list == 1));
        assert!(!p.multi);
    });
    click(cx, "撤销");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(4).unwrap().list, 0));
}

#[test]
fn calendar_separates_plan_due_and_notification() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    cx.run_until_parked();
    let tomorrow = cx.update(|_, cx| day(page.read(cx).at) + 1);
    click(cx, "待录入");
    click(cx, "截止时间");
    click(cx, "明天");
    click(cx, "确定");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(4).unwrap();
        assert_eq!(t.due, Some(tomorrow * 1440 + 1439));
        assert!(t.plan.is_none() && t.remind.is_none() && t.start.is_none());
    });
    click(cx, "提醒");
    click(cx, "明天");
    click(cx, "确定");
    click(cx, "加入今天");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(4).unwrap();
        assert_eq!(t.due, Some(tomorrow * 1440 + 1439));
        assert_eq!(t.remind, Some(tomorrow * 1440 + 540));
        assert_eq!(t.plan, Some(day(now())));
    });
    click(cx, "截止时间");
    click(cx, "清除");
    click(cx, "确定");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(4).unwrap();
        assert_eq!(t.due, None);
        assert_eq!(t.remind, Some(tomorrow * 1440 + 540));
    });
}

#[test]
fn reject_dependency_cycle_without_losing_the_selection() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    cx.run_until_parked();
    click(cx, "准备材料");
    click(cx, "添加关系");
    click(cx, "核对订单");
    click(cx, "保存关系");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Relation(2)));
        assert_eq!(p.form.related, vec![3]);
        let message = p.error.as_deref().unwrap();
        assert!(
            message.contains("准备材料") && message.contains("核对订单"),
            "{message}"
        );
        assert!(p.board.get(2).unwrap().deps.is_empty());
    });
    click(cx, "核对订单");
    click(cx, "待录入");
    click(cx, "保存关系");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().deps, vec![4]));
}

#[test]
fn confirm_unlinking_recycled_task_before_removing_its_prerequisite() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    cx.run_until_parked();
    click(cx, "全部 3");
    click(cx, "核对订单");
    click(cx, "删除任务");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(3).unwrap();
        assert!(t.trash.is_some() && t.deps == [2]);
    });
    cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(2, w, cx)));
    click(cx, "删除任务");
    cx.update(|_, cx| assert_eq!(page.read(cx).dialog, Some(Dialog::Trash(2))));
    click(cx, "取消");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(3).unwrap().deps, vec![2]));
    click(cx, "删除任务");
    click(cx, "解除关系并删除此项");
    cx.update(|_, cx| assert!(page.read(cx).board.get(3).unwrap().deps.is_empty()));
    click(cx, "撤销");
    click(cx, "回收站");
    click(cx, "恢复任务 · 核对订单");
    cx.update(|_, cx| {
        let task = page.read(cx).board.get(3).unwrap();
        assert!(task.trash.is_none() && task.deps == [2]);
    });
}

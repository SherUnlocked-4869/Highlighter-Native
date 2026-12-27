//! Exercise the real chooser callback through GPUI's TestPlatform. The test
//! manifest lives in the per-run .tmp directory owned by test-todo-ui.ps1.
use super::*;
use std::{fs, io::Write, path::PathBuf};

struct Sample(PathBuf);

impl Sample {
    fn new(name: &str, contents: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name);
        let mut f = fs::File::create_new(&path).unwrap();
        let file = Self(path);
        f.write_all(contents.as_bytes()).unwrap();
        file
    }

    fn choose(&self, cx: &mut VisualTestContext) {
        cx.simulate_path_prompt_response(|_| Some(vec![self.0.clone()]));
        cx.run_until_parked();
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
    }
}

fn open(app: &mut TestAppContext) -> (Entity<Page>, &mut VisualTestContext) {
    fixture();
    let (page, cx) = panel(app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    click(cx, "全部 3");
    (page, cx)
}

fn prompt(cx: &mut VisualTestContext) {
    click(cx, "转为待办");
    click(cx, "导入文件");
    assert!(cx.did_prompt_for_paths());
}

#[test]
fn csv_preview_links_only_checked_rows_retries_once_and_undo_restores_the_original_graph() {
    let mut app = TestAppContext::single();
    let (_page, cx) = open(&mut app);
    let before = load().unwrap();
    let file = Sample::new(
        "synthetic.csv",
        "\u{feff}标题,备注,截止时间\r\n整理报价,\"分列税费,保留\"\"含税价\"\"\n核对数量\",2030-05-15 12:00\r\n发给采购,等报价确认,\r\n",
    );
    prompt(cx);
    file.choose(cx);
    drop(file); // Review and save do not depend on continued file access.
    assert!(cx.debug_bounds("file-notice").is_some());
    assert!(cx.debug_bounds("核对原文").is_none());
    assert!(cx.debug_bounds("AI 分析").is_none());
    click(cx, "编辑第 2 项");
    click(cx, "添加关系");
    click(cx, "1 · 整理报价");
    click(cx, "确定");
    click(cx, "选择第 1 项");
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap(), before, "dangling prerequisite");
    click(cx, "选择第 1 项");
    FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
    click(cx, "创建 2 项");
    FAIL.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(load().unwrap(), before, "failed write");
    click(cx, "创建 2 项");
    let mut saved = load().unwrap();
    assert_eq!(saved.revision, before.revision + 1);
    assert_eq!(saved.tasks.len(), before.tasks.len() + 2);
    let [a, b] = &saved.tasks[..2] else {
        unreachable!()
    };
    assert_eq!(a.title, "整理报价");
    assert_eq!(a.notes, "分列税费,保留\"含税价\"\n核对数量");
    assert_eq!(a.due, parse_time("2030-05-15 12:00", true).unwrap());
    assert_eq!(b.title, "发给采购");
    assert!(b.due.is_none());
    assert!(a.id > before.high_water && b.id > before.high_water);
    assert_eq!(b.deps, [a.id]);
    for t in [a, b] {
        assert_eq!(t.source, "文件导入");
        assert!(t.reference.is_none() && t.original.is_empty());
    }
    let (first, second) = (a.id, b.id);
    let at = now();
    assert!(!saved.ready(second, at));
    assert_eq!(saved.complete(first, at).unwrap(), [second]);
    assert!(saved.ready(second, at));
    click(cx, "撤销");
    let undone = load().unwrap();
    assert_eq!(undone.tasks, before.tasks);
    assert!(undone.high_water >= saved.high_water);
}

#[test]
fn cancelled_invalid_or_delayed_file_selection_cannot_overwrite_a_manual_review() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let before = load().unwrap();
    prompt(cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        None
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.editor.is_none() && p.error.is_none());
    });
    prompt(cx);
    Sample::new("missing-title.csv", "备注\n缺少标题列").choose(cx);
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.editor.is_none() && p.error.is_some());
        assert!(!p.error.as_ref().unwrap().contains("missing-title.csv"));
    });
    prompt(cx);
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.begin_import(runtime::Transfer::default(), w, cx)
        });
    });
    cx.run_until_parked();
    cx.simulate_input("手工录入");
    click(cx, "手动整理");
    Sample::new("delayed.md", "- [ ] 迟到的草稿").choose(cx);
    assert_eq!(load().unwrap(), before);
    assert!(cx.debug_bounds("核对原文").is_some());
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap().tasks[0].title, "手工录入");
}

#[test]
fn escape_discards_the_old_picker_and_retry_warns_about_a_local_duplicate() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    prompt(cx);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!page.read(cx).modal()));
    prompt(cx);
    // GPUI responds to the cancelled dialog first. The new one must stay active.
    Sample::new("old.md", "- [ ] 取消").choose(cx);
    assert!(cx.did_prompt_for_paths());
    cx.update(|_, cx| assert!(page.read(cx).editor.is_none()));
    Sample::new("retry.md", "- [ ] 核对订单").choose(cx);
    assert!(cx.debug_bounds("file-warning").is_some());
    click(cx, "创建 1 项");
    let saved = load().unwrap();
    assert_eq!(saved.tasks.len(), 4);
    assert_eq!(saved.tasks[0].title, "核对订单");
    assert!(saved.tasks[0].deps.is_empty());
    assert_eq!(saved.get(3).unwrap().deps, [2]);
}

#[test]
fn duplicate_warnings_follow_changes_while_the_picker_is_open() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    prompt(cx);
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.get_mut(2).unwrap().title = "材料已更新".into();
        disk.revision += 1;
    }
    cx.update(|w, cx| page.update(cx, |p, cx| p.load(w, cx)));
    cx.run_until_parked();
    Sample::new("renamed.md", "- [ ] 准备材料\n- [ ] 材料已更新").choose(cx);
    assert!(cx.debug_bounds("file-warning").is_none());
    click(cx, "编辑第 2 项");
    assert!(cx.debug_bounds("file-warning").is_some());
    click(cx, "取消");
}

#[test]
fn invalid_file_releases_queued_navigation_and_keeps_errors_out_of_alerts() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let before = load().unwrap();
    let file = Sample::new("bad-header.csv", "备注\n缺少标题列");
    for (id, alerts) in [(2, false), (3, true)] {
        prompt(cx);
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_request(vec![id], alerts, w, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| assert_ne!(page.read(cx).selected, Some(id)));
        file.choose(cx);
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert_eq!(p.selected, Some(id));
            assert!(p.editor.is_none());
            if alerts {
                assert_eq!(p.dialog, Some(Dialog::Alerts));
                assert!(p.error.is_none());
            }
        });
        if alerts {
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert!(p.dialog.is_none());
            assert!(p.error.as_deref().unwrap().contains("CSV"));
        });
    }
    assert_eq!(load().unwrap(), before);
}

#[test]
fn markdown_excludes_code_and_only_recreates_completed_rows_by_explicit_choice() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let before = load().unwrap();
    click(cx, "本地合成");
    prompt(cx);
    Sample::new(
        "synthetic.md",
        "# 清单\n- [ ] 整理报价\n  - [x] 旧任务\n~~~\n- [ ] 代码示例\n~~~\n",
    )
    .choose(cx);
    assert!(cx.debug_bounds("创建 1 项").is_some());
    assert!(cx.debug_bounds("编辑第 3 项").is_none());
    click(cx, "查看原文件提示");
    assert!(cx.debug_bounds("file-warning").is_some());
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("重新确认");
    click(cx, "选择第 2 项");
    cx.update(|w, cx| page.update(cx, |p, cx| assert!(!p.can_leave(Leave::Close, w, cx))));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-enter");
    assert_eq!(load().unwrap(), before);
    cx.simulate_keystrokes("escape");
    click(cx, "创建 2 项");
    let saved = load().unwrap();
    assert_eq!(saved.tasks.len(), before.tasks.len() + 2);
    assert_eq!(saved.tasks[0].title, "整理报价");
    assert_eq!(saved.tasks[1].title, "重新确认");
    for t in &saved.tasks[..2] {
        assert_eq!(t.list, before.lists[0].id);
        assert!(t.deps.is_empty() && t.done.is_none() && !t.skipped);
    }
}

#[test]
fn repaired_title_and_exclusions_survive_a_concurrent_edit_until_explicit_retry() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let preview =
        model::import_file::parse("标题,截止时间\n,2030-05-15\n\"多行\n标题\",错误", true).unwrap();
    cx.update(|w, cx| page.update(cx, |p, cx| p.open_file_import(preview, w, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("创建 0 项").is_some());
    click(cx, "查看原文件提示");
    assert!(cx.debug_bounds("file-warning").is_some());
    click(cx, "查看原文件提示");
    assert!(cx.debug_bounds("file-warning").is_some());
    click(cx, "选择第 1 项");
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "编辑第 1 项");
    cx.simulate_input("补上标题");
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.get_mut(2).unwrap().title = "其他窗口的修改".into();
        disk.revision += 1;
    }
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap().tasks.len(), 3);
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().title, "其他窗口的修改"));
    click(cx, "创建 1 项");
    let saved = load().unwrap();
    assert_eq!(saved.tasks.len(), 4);
    assert_eq!(saved.tasks[0].title, "补上标题");
    assert_eq!(saved.tasks[0].due, parse_time("2030-05-15", true).unwrap());
    assert_eq!(saved.get(2).unwrap().title, "其他窗口的修改");
}

#[test]
fn a_large_review_searches_prerequisites_by_visible_number_and_title_without_losing_links() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let before = load().unwrap();
    let mut rows: String = (1..500).map(|i| format!("- [ ] 任务 {i}\n")).collect();
    rows.push_str("- [ ] Last 合成末项\n");
    let preview = model::import_file::parse(&rows, false).unwrap();
    cx.update(|w, cx| page.update(cx, |p, cx| p.open_file_import(preview, w, cx)));
    click(cx, "添加关系");
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    let body = cx.debug_bounds("conversion-body").unwrap();
    let choices = cx.debug_bounds("draft-links").unwrap();
    assert!(
        body.contains(&choices.origin)
            && body.contains(&choices.bottom_right())
            && choices.size.height >= px(32.),
        "{body:?} {choices:?}"
    );
    assert!(cx.debug_bounds("1 · 任务 1").is_none());
    assert!(cx.debug_bounds("500 · Last 合成末项").is_none());
    cx.simulate_event(gpui::ScrollEvent {
        position: choices.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-30000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("500 · Last 合成末项").is_some());
    cx.simulate_input("没有这种标题");
    cx.run_until_parked();
    assert!(cx.debug_bounds("draft-link-empty").is_some());
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("last");
    click(cx, "500 · Last 合成末项");
    click(cx, "draft-link-search");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("299");
    click(cx, "299 · 任务 299");
    click(cx, "确定");
    cx.simulate_resize(size(px(1280.), px(860.)));
    click(cx, "添加关系");
    assert!(cx.debug_bounds("2 · 任务 2").is_some());
    cx.simulate_input("500");
    click(cx, "500 · Last 合成末项");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(load().unwrap(), before);
    click(cx, "创建 500 项");
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), before.tasks.len() + 500);
    assert_eq!(b.tasks[0].deps, [b.tasks[499].id, b.tasks[298].id]);
    click(cx, "撤销");
    let undone = load().unwrap();
    assert_eq!(undone.tasks, before.tasks);
    assert!(undone.high_water >= b.high_water);
}

#[test]
fn narrow_review_reaches_the_last_checkbox_and_cancels_without_writing() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let before = load().unwrap();
    cx.simulate_resize(size(px(680.), px(450.)));
    let rows: String = (1..=500).map(|i| format!("- [ ] 任务 {i}\n")).collect();
    let preview = model::import_file::parse(&rows, false).unwrap();
    cx.update(|w, cx| page.update(cx, |p, cx| p.open_file_import(preview, w, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("编辑第 500 项").is_none());
    let body = cx.debug_bounds("conversion-body").unwrap();
    let position = cx.debug_bounds("编辑第 1 项").unwrap().center();
    assert!(body.contains(&position));
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-30000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    for label in ["选择第 500 项", "编辑第 500 项", "删除第 500 项"] {
        let b = cx.debug_bounds(label).unwrap();
        assert!(body.contains(&b.center()), "{label} {b:?} {body:?}");
    }
    click(cx, "选择第 500 项");
    assert!(cx.debug_bounds("创建 499 项").unwrap().bottom() < px(450.));
    click(cx, "删除第 500 项");
    click(cx, "新增待办");
    assert!(
        cx.debug_bounds("创建 500 项").is_some(),
        "reused ID inherited the exclusion"
    );
    assert!(cx.debug_bounds("file-warning").is_none());
    click(cx, "取消");
    cx.update(|_, cx| assert!(page.read(cx).editor.is_none()));
    assert_eq!(load().unwrap(), before);
}

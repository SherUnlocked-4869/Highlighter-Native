use super::*;
use highlighter_host::ai::todo::Extraction;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub(in crate::todo) struct Destination {
    pub name: String,
    pub model: String,
}
impl Destination {
    pub fn document_address(&self) -> String {
        "http://127.0.0.1/mock".into()
    }
}

static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
static PAUSE: Mutex<Option<async_channel::Receiver<()>>> = Mutex::new(None);
static NO_MODEL: AtomicBool = AtomicBool::new(false);

pub(in crate::todo) async fn hold_reply() {
    let wait = PAUSE.lock().unwrap().take();
    if let Some(rx) = wait {
        let _ = rx.recv().await;
    }
}

fn pause_reply() -> async_channel::Sender<()> {
    let (release, rx) = async_channel::bounded(1);
    *PAUSE.lock().unwrap() = Some(rx);
    release
}
pub(in crate::todo) fn destination() -> Result<Destination, String> {
    if NO_MODEL.load(Ordering::Relaxed) {
        return Err("模拟未配置".into());
    }
    Ok(Destination {
        name: "本地测试".into(),
        model: "synthetic".into(),
    })
}
pub(in crate::todo) fn analyze(
    text: &str,
    _: &Destination,
    cancel: &AtomicBool,
) -> Result<Extraction, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("已停止生成".into());
    }
    SENT.lock().unwrap().push(text.to_owned());
    if text.contains("模拟失败") {
        return Err("模拟失败".into());
    }
    if text.contains("演示机房") {
        let at = parse_time("2030-05-14 09:00", false)?.unwrap();
        return Extraction::from_reply(r#"{"tasks":[]}"#, text, at);
    }
    if text == "合成可做时刻" {
        let at = now();
        let start = format_time((day(at) + 1) * 1440 + 720);
        return Extraction::from_reply(
            &format!(
                r#"{{"tasks":[{{"id":1,"title":"核对演示服务","notes":"","start":"{start}","due":null,"depends_on":[]}}]}}"#
            ),
            text,
            at,
        );
    }
    Extraction::from_reply(
        r#"{"tasks":[
            {"id":1,"title":"核实报价","notes":"单列税费","due":"2030-05-15 12:00","depends_on":[]},
            {"id":2,"title":"发送采购","notes":"","due":null,"depends_on":[1]},
            {"id":3,"title":"预约会议","notes":"","due":null,"depends_on":[]}
        ]}"#,
        text,
        parse_time("2030-05-14 09:00", false)?.unwrap(),
    )
}

fn open<'a>(app: &'a mut TestAppContext, text: &str) -> (Entity<Page>, &'a mut VisualTestContext) {
    fixture();
    SENT.lock().unwrap().clear();
    let (page, cx) = panel(app, Surface::Import);
    cx.simulate_resize(size(px(626.), px(636.)));
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.begin_import(
                runtime::Transfer {
                    text: text.into(),
                    source: "划词".into(),
                    original: "未选中的原文".into(),
                    ..Default::default()
                },
                w,
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert!(SENT.lock().unwrap().is_empty());
    (page, cx)
}

fn input_text(cx: &mut VisualTestContext, field: &'static str, value: &str) {
    let b = cx.debug_bounds(field).unwrap();
    cx.simulate_click(
        gpui::point(b.center().x, b.bottom() - px(12.)),
        Default::default(),
    );
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(value);
    cx.run_until_parked();
}

#[test]
fn checked_clock_matches_use_visible_row_numbers_and_are_revoked_after_edits() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(
        &mut app,
        "不发这一行 明日 12:00\n\n通知 明日 12:00\n核对 明日 12:00",
    );
    click(cx, "选择第 1 行");
    click(cx, "AI 分析");
    click(cx, "核对时间");
    assert!(cx.debug_bounds("time-source-1").is_none());
    assert!(cx.debug_bounds("time-source-2").is_some());
    click(cx, "下一处 1/2");
    assert!(cx.debug_bounds("time-source-3").is_some());
    assert_eq!(
        &*SENT.lock().unwrap(),
        &["通知 明日 12:00\n核对 明日 12:00"]
    );
    click(cx, "截止日期");
    click(cx, "清除");
    click(cx, "确定");
    assert!(cx.debug_bounds("time-proof-details").is_none());
    assert_eq!(SENT.lock().unwrap().len(), 1);
}

#[test]
fn empty_ai_list_uses_only_checked_notice_text_for_uncommitted_local_suggestions() {
    let mut app = TestAppContext::single();
    let notice = "演示机房搬迁, 预计于今日17点整至明日12点整, 测试机器人所有业务将不可使用";
    let (_, cx) = open(&mut app, &format!("{notice}\n取消的无关内容"));
    let before = load().unwrap();
    click(cx, "选择第 2 行");
    click(cx, "AI 分析");
    assert_eq!(&*SENT.lock().unwrap(), &[notice]);
    assert!(cx.debug_bounds("local-notice-drafts").is_some());
    assert!(cx.debug_bounds("创建 2 项").is_some());
    assert_eq!(load().unwrap(), before);
    click(cx, "编辑第 2 项");
    assert!(cx.debug_bounds("local-notice-drafts").is_some());
    input_text(cx, "ai-title", "检查演示系统");
    click(cx, "创建 2 项");
    let saved = load().unwrap();
    let [a, b] = &saved.tasks[..2] else {
        unreachable!()
    };
    assert_eq!(a.due, parse_time("2030-05-14 17:00", true).unwrap());
    assert_eq!(b.start, parse_time("2030-05-15 12:00", false).unwrap());
    assert!(b.due.is_none() && b.deps.is_empty());
    assert_eq!(b.title, "检查演示系统");
    for t in [a, b] {
        assert!(t.remind.is_none() && t.alarms.is_empty());
        assert!(!t.notes.contains("无关") && t.original.is_empty());
    }
    click(cx, "撤销本次转入");
    assert_eq!(load().unwrap().tasks, before.tasks);
}

#[test]
fn a_short_window_can_keep_only_the_restart_check_and_revisit_the_source() {
    let mut app = TestAppContext::single();
    let notice = "演示机房维护，今天17:00至明天12:00，测试服务不可用";
    let (_, cx) = open(&mut app, notice);
    cx.simulate_resize(size(px(436.), px(360.)));
    click(cx, "AI 分析");
    let body = cx.debug_bounds("conversion-body").unwrap();
    for label in [
        "local-notice-drafts",
        "选择第 1 项",
        "选择第 2 项",
        "ai-title",
    ] {
        let b = cx.debug_bounds(label).unwrap();
        assert!(body.contains(&b.center()), "{label} {body:?} {b:?}");
    }
    click(cx, "选择第 1 项");
    click(cx, "核对原文");
    click(cx, "返回清单");
    assert!(cx.debug_bounds("local-notice-drafts").is_some());
    assert_eq!(&*SENT.lock().unwrap(), &[notice]);
    click(cx, "创建 1 项");
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), 4);
    assert_eq!(
        b.tasks[0].start,
        parse_time("2030-05-15 12:00", false).unwrap()
    );
    assert!(b.tasks[0].due.is_none() && b.tasks[0].remind.is_none());
}

#[test]
fn deselecting_a_prerequisite_does_not_delete_a_link_or_lose_edits() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "先确认，然后通知采购");
    click(cx, "AI 分析");
    input_text(cx, "ai-title", "先确认");
    click(cx, "选择第 1 项");
    click(cx, "创建 2 项");
    assert!(cx.debug_bounds("conversion-error").is_some());
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "选择第 1 项");
    click(cx, "选择第 3 项");
    click(cx, "删除第 3 项");
    click(cx, "新增待办");
    assert!(cx.debug_bounds("创建 3 项").is_some());
    click(cx, "选择第 3 项");
    click(cx, "创建 2 项");
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), 5);
    assert_eq!(b.tasks[0].title, "先确认");
    assert_eq!(b.tasks[1].deps, [b.tasks[0].id]);
}

#[test]
fn manual_draft_selection_is_independent_of_checked_source_lines() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "未选原文\n核对附件\n另行处理");
    click(cx, "选择第 1 行");
    click(cx, "逐行拆分");
    click(cx, "手动整理");
    click(cx, "选择第 2 项");
    click(cx, "选择第 1 项");
    click(cx, "创建 0 项");
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "选择第 1 项");
    click(cx, "创建 1 项");
    assert!(SENT.lock().unwrap().is_empty());
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), 4);
    assert_eq!(b.tasks[0].title, "核对附件");
}

#[test]
fn a_blank_result_never_replaces_prior_edits_or_converts_unrelated_text() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "演示机房已巡检完毕");
    let before = load().unwrap();
    click(cx, "AI 分析");
    assert!(cx.debug_bounds("手动整理").is_some());
    assert!(cx.debug_bounds("conversion-error").is_some());
    assert!(cx.debug_bounds("新增待办").is_none());
    click(cx, "手动整理");
    input_text(cx, "ai-title", "已有编辑");
    click(cx, "核对原文");
    input_text(
        cx,
        "conversion-text",
        "演示机房维护。今天17:00至明天12:00，门户暂停服务",
    );
    click(cx, "重新分析");
    click(cx, "分析并替换");
    assert!(cx.debug_bounds("local-notice-drafts").is_none());
    assert!(cx.debug_bounds("conversion-error").is_some());
    click(cx, "返回清单");
    click(cx, "创建 1 项");
    let saved = load().unwrap();
    assert_eq!(saved.tasks.len(), before.tasks.len() + 1);
    assert_eq!(saved.tasks[0].title, "已有编辑");
    assert_eq!(SENT.lock().unwrap().len(), 2);
}

#[test]
fn review_can_correct_or_clear_a_start_and_rejects_a_deadline_before_it() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "合成可做时刻");
    let before = load().unwrap();
    let today = day(now());
    click(cx, "截止日期");
    click(cx, "今天");
    click(cx, "确定");
    click(cx, "AI 分析");
    click(cx, "可做时间");
    click(cx, "清除");
    click(cx, "确定");
    click(cx, "可做时间");
    click(cx, "明天");
    click(cx, "选择时间");
    click(cx, "增加小时");
    click(cx, "确定");
    click(cx, "截止日期");
    click(cx, "今天");
    click(cx, "确定");
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap(), before);
    click(cx, "截止日期");
    click(cx, "清除");
    click(cx, "确定");
    click(cx, "创建 1 项");
    let saved = load().unwrap();
    let task = &saved.tasks[0];
    assert_eq!(task.start, Some((today + 1) * 1440 + 60));
    assert!(task.due.is_none() && task.remind.is_none());
    click(cx, "撤销本次转入");
    assert_eq!(load().unwrap().tasks, before.tasks);
}

#[test]
fn ai_review_only_sends_checked_text_and_saves_edited_relationships_together() {
    let mut app = TestAppContext::single();
    let (_page, cx) = open(&mut app, "核实报价\n排除此行\n发送采购");
    click(cx, "选择第 2 行");
    click(cx, "AI 分析");
    assert_eq!(&*SENT.lock().unwrap(), &["核实报价\n发送采购"]);
    assert_eq!(load().unwrap().tasks.len(), 3);
    let body = cx.debug_bounds("conversion-body").unwrap();
    for id in [
        "编辑第 1 项",
        "编辑第 2 项",
        "编辑第 3 项",
        "ai-title",
        "ai-notes",
        "截止日期",
        "添加关系",
    ] {
        let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        assert!(
            body.contains(&b.center()) && b.size.width > px(60.),
            "{id} {b:?} {body:?}"
        );
    }
    click(cx, "添加关系");
    click(cx, "2 · 发送采购");
    click(cx, "确定");
    click(cx, "编辑第 2 项");
    input_text(cx, "ai-notes", "请走邮件");
    click(cx, "截止日期");
    click(cx, "明天");
    click(cx, "确定");
    click(cx, "删除第 3 项");
    click(cx, "新增待办");
    input_text(cx, "ai-title", "跟踪回执");
    click(cx, "添加关系");
    click(cx, "2 · 发送采购");
    click(cx, "确定");
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "创建 3 项");
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), 6);
    let rows = &b.tasks[..3];
    assert!(
        rows.iter()
            .all(|r| r.source == "划词" && r.original.is_empty())
    );
    assert_eq!(rows[0].title, "核实报价");
    assert_eq!(rows[0].notes, "单列税费");
    assert!(rows[0].deps.is_empty());
    assert_eq!(rows[0].due, parse_time("2030-05-15 12:00", true).unwrap());
    assert_eq!(rows[1].notes, "请走邮件");
    assert_eq!(rows[1].due.map(day), Some(day(now()) + 1));
    assert_eq!(rows[1].deps, [rows[0].id]);
    assert_eq!(rows[2].title, "跟踪回执");
    assert_eq!(rows[2].deps, [rows[1].id]);
    click(cx, "撤销本次转入");
    assert_eq!(load().unwrap().tasks.len(), 3);
}

#[test]
fn stale_reanalysis_or_failed_saves_cannot_destroy_review_edits() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "核实报价后发送");
    click(cx, "AI 分析");
    input_text(cx, "ai-title", "核对材料");
    click(cx, "核对原文");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("模拟失败");
    cx.run_until_parked();
    click(cx, "重新分析");
    click(cx, "保留草稿");
    assert_eq!(SENT.lock().unwrap().len(), 1);
    click(cx, "重新分析");
    click(cx, "分析并替换");
    assert_eq!(SENT.lock().unwrap()[1], "模拟失败");
    click(cx, "返回清单");
    click(cx, "编辑第 2 项");
    click(cx, "添加关系");
    assert!(cx.debug_bounds("1 · 核对材料").is_some());
    click(cx, "取消");
    click(cx, "删除第 1 项");
    FAIL.store(true, Ordering::Relaxed);
    click(cx, "创建 2 项");
    FAIL.store(false, Ordering::Relaxed);
    assert_eq!(load().unwrap().tasks.len(), 3);
    assert!(cx.debug_bounds("编辑第 2 项").is_some());
    click(cx, "创建 2 项");
    let b = load().unwrap();
    assert_eq!(b.tasks.len(), 5);
    assert_eq!(b.tasks[0].title, "发送采购");
    assert!(b.tasks[0].deps.is_empty());
}

#[test]
fn manual_drafts_can_start_empty_and_return_to_zero_in_a_compact_window() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "");
    cx.simulate_resize(size(px(436.), px(360.)));
    click(cx, "手动整理");
    click(cx, "删除第 1 项");
    click(cx, "创建 0 项");
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "新增待办");
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap().tasks.len(), 3);
    input_text(cx, "ai-title", "手工记录");
    click(cx, "创建 1 项");
    assert!(SENT.lock().unwrap().is_empty());
    assert_eq!(load().unwrap().tasks[0].title, "手工记录");
}

#[test]
fn slow_responses_do_not_replace_edited_text_or_a_newer_request() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "第一版");
    let stale = pause_reply();
    click(cx, "AI 分析");
    assert!(cx.debug_bounds("停止分析").is_some());
    input_text(cx, "conversion-text", "第二版");
    assert!(cx.debug_bounds("AI 分析").is_some());
    let current = pause_reply();
    click(cx, "AI 分析");
    stale.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("停止分析").is_some());
    assert!(cx.debug_bounds("新增待办").is_none());
    click(cx, "停止分析");
    current.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("新增待办").is_none());
    assert_eq!(&*SENT.lock().unwrap(), &["第一版", "第二版"]);
    click(cx, "手动整理");
    click(cx, "创建 1 项");
    assert_eq!(load().unwrap().tasks[0].title, "第二版");
}

#[test]
fn missing_model_is_not_a_blocker_for_manual_work_or_a_silent_send_after_setup() {
    let mut app = TestAppContext::single();
    NO_MODEL.store(true, Ordering::Relaxed);
    let (_, cx) = open(&mut app, "先核对");
    cx.simulate_resize(size(px(436.), px(360.)));
    click(cx, "重新读取模型");
    assert!(cx.debug_bounds("analysis-unavailable").is_some());
    assert!(cx.debug_bounds("AI 分析").is_none());
    assert!(SENT.lock().unwrap().is_empty());
    NO_MODEL.store(false, Ordering::Relaxed);
    click(cx, "重新读取模型");
    assert!(cx.debug_bounds("analysis-unavailable").is_none());
    assert!(SENT.lock().unwrap().is_empty());
    assert!(cx.debug_bounds("手动整理").is_some());
    click(cx, "AI 分析");
    assert_eq!(SENT.lock().unwrap().len(), 1);
    assert!(cx.debug_bounds("创建 3 项").is_some());
    assert_eq!(load().unwrap().tasks.len(), 3);
}

#[test]
fn a_new_task_is_visible_and_editable_at_minimum_window_size() {
    let mut app = TestAppContext::single();
    let (_, cx) = open(&mut app, "核实报价，安排后续");
    cx.simulate_resize(size(px(436.), px(360.)));
    click(cx, "AI 分析");
    click(cx, "新增待办");
    let body = cx.debug_bounds("conversion-body").unwrap();
    let title = cx.debug_bounds("ai-title").unwrap();
    assert!(body.contains(&cx.debug_bounds("编辑第 4 项").unwrap().center()));
    assert!(
        body.contains(&title.center()) && title.bottom() <= body.bottom(),
        "{title:?} {body:?}"
    );
    cx.simulate_input("跟踪回执");
    click(cx, "创建 4 项");
    assert_eq!(load().unwrap().tasks[3].title, "跟踪回执");
}

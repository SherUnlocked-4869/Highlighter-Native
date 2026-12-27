//! The time shown in the repeat editor is a snapshot, never a timer.
//! Cache only the display text, not a second copy of the board or an edit.
use super::*;
use platform_win::{
    locale::{pick, tr_error},
    tr_format,
};
use std::{cell::RefCell, sync::Weak};

#[derive(Default)]
pub(super) struct Trial {
    at: i64,
    cache: RefCell<Option<Cache>>,
}

struct Cache {
    board: Weak<Board>,
    id: u64,
    rule: Option<Repeat>,
    result: Result<String, String>,
}

impl Trial {
    pub fn reset(&mut self, at: i64) {
        self.at = at;
        self.cache.get_mut().take();
    }

    pub fn at(&self) -> i64 {
        self.at
    }
}

fn describe(preview: Option<model::RepeatPreview>) -> String {
    let Some(preview) = preview else {
        return pick("不会生成下一项。", "No new occurrence.", "不會產生下一項。").to_owned();
    };
    let task = &preview.task;
    let mut result = Vec::new();
    if preview.existing {
        let state = if task.trash.is_some() {
            pick("已在回收站", "in trash", "已在回收站")
        } else if task.skipped {
            pick("已跳过", "skipped", "已跳過")
        } else if task.done.is_some() {
            pick("已完成", "completed", "已完成")
        } else {
            pick("未完成", "open", "未完成")
        };
        result.push(tr_format!(
            "已有后续（{state}），保留日期和内容，不会再生成",
            "Existing occurrence ({state}). Dates and content are preserved. No duplicate.",
            "已有後續（{state}），保留日期和內容，不會再產生"
        ));
    }
    let none = || pick("未设", "None", "未設").to_owned();
    let start = task.start.map(format_time).unwrap_or_else(none);
    let plan = task.plan.map(format_day).unwrap_or_else(none);
    let due = task.due.map(format_time).unwrap_or_else(none);
    let remind = if task.active() {
        task.pending_reminders().min().map(format_time)
    } else {
        None
    }
    .unwrap_or_else(|| pick("无", "None", "無").to_owned());
    result.push(tr_format!(
        "下次可做 {start} · 计划 {plan}",
        "Available {start} · Plan {plan}",
        "下次可做 {start} · 計畫 {plan}"
    ));
    result.push(tr_format!(
        "截止 {due} · 最早待提醒 {remind}",
        "Due {due} · First pending reminder {remind}",
        "截止 {due} · 最早待提醒 {remind}"
    ));
    result.join("\n")
}

impl Page {
    pub(super) fn repeat_summary(&self, id: u64, cx: &App) -> Result<String, String> {
        if self.form.extra.read(cx).composing()
            && matches!(self.form.repeat, Some(Repeat::After(_)))
        {
            return Err(pick(
                "请完成间隔天数输入",
                "Finish entering the interval",
                "請完成間隔天數輸入",
            )
            .into());
        }
        let rule = self.form.repeat_rule(cx)?;
        let trial = &self.form.trial;
        if let Some(saved) = trial.cache.borrow().as_ref()
            && saved.id == id
            && saved.rule == rule
            && saved
                .board
                .upgrade()
                .is_some_and(|b| Arc::ptr_eq(&b, &self.board))
        {
            return saved.result.clone();
        }
        let result = self
            .form_task(id)
            .and_then(|_| self.board.preview_repeat(id, rule, trial.at()))
            .map(describe);
        *trial.cache.borrow_mut() = Some(Cache {
            board: Arc::downgrade(&self.board),
            id,
            rule,
            result: result.clone(),
        });
        result
    }

    pub(super) fn repeat_trial(&self, id: u64, cx: &Context<Self>) -> Div {
        let at = format_time(self.form.trial.at());
        let result = self.repeat_summary(id, cx);
        let c = colors();
        let color = if result.is_ok() {
            c.secondary
        } else {
            c.danger
        };
        let refresh = pick("刷新试算", "Recalculate", "重新試算");
        column()
            .flex_none()
            .gap(px(4.))
            .p(px(8.))
            .rounded(edge(6.))
            .bg(rgb(c.canvas))
            .text_size(px(12.))
            .line_height(px(18.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .items_center()
                    .child(tr_format!(
                        "若现在完成 · {at}",
                        "If completed now · {at}",
                        "若現在完成 · {at}"
                    ))
                    .child(
                        tap("repeat-refresh", refresh)
                            .h(px(24.))
                            .text_color(rgb(c.link))
                            .child(refresh)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.dialog == Some(Dialog::Repeat(id)) {
                                    this.form.trial.reset(now());
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("repeat-trial")
                    .debug_selector(|| "repeat-trial".into())
                    .text_color(rgb(color))
                    .child(result.unwrap_or_else(|message| tr_error(&message))),
            )
    }
}

use super::*;
use crate::clipboard::outgoing;
use platform_win::locale::tr;
use std::{
    fs::File,
    io::{ErrorKind, Write},
    path::Path,
};

fn bounds(from: &str, to: &str) -> Result<(i64, i64), String> {
    let d = |s: &str| {
        parse_time(s, false)?
            .map(day)
            .ok_or_else(|| "请选择起止日期".to_owned())
    };
    let (from, to) = (d(from)?, d(to)?);
    if from > to {
        return Err("开始日期不能晚于结束日期".into());
    }
    Ok((from, to))
}

// Never truncate an existing report. A BOM lets Excel read the UTF-8 header.
fn write_csv(dir: &Path, stamp: &str, contents: &str) -> Result<String, String> {
    for suffix in 0..1000 {
        let name = if suffix == 0 {
            format!("待办回顾-{stamp}.csv")
        } else {
            format!("待办回顾-{stamp}-{suffix}.csv")
        };
        let path = dir.join(&name);
        let mut f = match File::create_new(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("无法新建 CSV，请选择可写的目录".into()),
        };
        if f.write_all(b"\xef\xbb\xbf")
            .and_then(|_| f.write_all(contents.as_bytes()))
            .and_then(|_| f.sync_all())
            .is_err()
        {
            return Err(format!(
                "写入失败，{name} 可能不完整。请检查磁盘空间后重试。"
            ));
        }
        return Ok(name);
    }
    Err("同名文件过多，请更换导出目录".into())
}

impl Page {
    fn report_range(&self, cx: &App) -> Result<(i64, i64, Option<u64>), String> {
        let f = &self.form;
        let (from, to) = bounds(f.date.read(cx).query(), f.title.read(cx).query())?;
        Ok((from, to, (!f.all_lists).then_some(f.list)))
    }

    fn export(&mut self, csv: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let panel = self.hwnd;
        let sequence = (!csv).then(outgoing::sequence);
        let (from, to, list) = match self.report_range(cx) {
            Ok(values) => values,
            Err(e) => return self.fail(e, cx),
        };
        let at = self.at;
        let board = self.board.clone();
        if board.review_ids(from, to, at, list).is_empty() {
            self.fail("当前范围没有可导出的任务", cx);
            return;
        }
        let folder = csv.then(|| {
            cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(tr("选择待办回顾保存目录").into()),
            })
        });
        self.saving = true;
        self.mark(cx);
        self.error = None;
        cx.spawn_in(w, async move |owner, cx| {
            let dest = if let Some(prompt) = folder {
                match prompt.await {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => Ok(paths.into_iter().next()),
                    Ok(Ok(None)) => Err(None),
                    _ => Err(Some("无法打开目录选择窗口".to_owned())),
                }
            } else {
                Ok(None)
            };
            let out = match dest {
                Ok(path) => {
                    cx.background_spawn(async move {
                        match path {
                            Some(dir) => {
                                let data = board.export_at(
                                    &board.review_ids(from, to, at, list),
                                    true,
                                    at,
                                );
                                write_csv(&dir, &format_day(day(at)), &data).map_err(Some)
                            }
                            None => {
                                let Some(seq) = sequence.filter(|s| *s != 0 && panel != 0) else {
                                    return Err(Some("窗口或剪贴板已变化，未复制".into()));
                                };
                                let value = board.review_list(from, to, at, list);
                                outgoing::copy_text_at(panel as HWND, seq, &value).map_err(Some)
                            }
                        }
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            let _ = owner.update_in(cx, |this, w, cx| {
                this.saving = false;
                this.mark(cx);
                match out {
                    Ok(value) => {
                        this.dialog = None;
                        if csv {
                            this.toast(format!("已导出 {value}"), cx);
                        } else {
                            this.toast("已复制 Markdown 回顾", cx);
                        }
                        w.focus(&this.focus, cx);
                        this.show_request(w, cx);
                    }
                    Err(Some(e)) => this.fail(e, cx),
                    Err(None) => {}
                }
                if this.reload_pending {
                    this.load(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn report(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let mut presets = row().gap(px(5.));
        for (i, (days, label)) in [(1, "今天"), (7, "近 7 天"), (30, "近 30 天")]
            .into_iter()
            .enumerate()
        {
            presets = presets.child(
                button(("review-days", i), label, "")
                    .when(self.form.range == days, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.form.range = days;
                        let today = day(now());
                        input::sync_text(
                            &this.form.date,
                            &format_day(today - days as i64 + 1),
                            w,
                            cx,
                        );
                        input::sync_text(&this.form.title, &format_day(today), w, cx);
                        this.error = None;
                        cx.notify();
                    })),
            );
        }
        let mut d = column()
            .gap(px(10.))
            .child(presets)
            .child(
                row()
                    .gap(px(9.))
                    .child(tag("开始日期", &self.form.date))
                    .child(tag("结束日期", &self.form.title)),
            )
            .child(self.form_lists(true, cx));
        let (from, to, list) = match self.report_range(cx) {
            Err(e) => {
                return d
                    .child(muted(platform_win::locale::tr_error(&e)).text_color(rgb(c.danger)));
            }
            Ok(range) => range,
        };
        let ids = self.board.review_ids(from, to, self.at, list);
        d = d.child(muted(platform_win::tr_format!(
            "共 {} 项 · 含当前仍在等待或逾期的任务",
            "{} tasks · Includes all waiting and overdue tasks",
            "共 {} 項 · 含目前仍在等待或逾期的任務",
            ids.len()
        )));
        let mut preview = column()
            .gap(px(5.))
            .p(px(10.))
            .rounded(edge(8.))
            .bg(rgb(c.canvas));
        for &id in ids.iter().take(60) {
            let Some(t) = self.rows.task(&self.board, id) else {
                continue;
            };
            let (status, ink) = if t.skipped {
                ("已跳过", c.secondary)
            } else if let Some(done) = t.done {
                if t.due.is_some_and(|d| d < done) {
                    ("逾期完成", c.warning)
                } else {
                    ("已完成", c.success)
                }
            } else if t.active() && t.due.is_some_and(|d| d < self.at) {
                ("已逾期", c.danger)
            } else if !self.rows.status(id).ready {
                ("等待中", c.warning)
            } else {
                ("未完成", c.link)
            };
            preview = preview.child(
                row()
                    .gap(px(9.))
                    .child(text(t.title.clone()).flex_1())
                    .child(muted(
                        t.done
                            .or(t.due)
                            .map(|n| format_day(day(n)))
                            .unwrap_or_default(),
                    ))
                    .child(muted(tr(status)).text_color(rgb(ink))),
            );
        }
        if ids.len() > 60 {
            preview = preview.child(muted(tr("预览前 60 项，导出包含全部结果。")));
        }
        if ids.is_empty() {
            preview = preview.child(muted(tr("当前范围暂无任务")));
        }
        d.child(
            div()
                .id("review-list")
                .max_h(px(190.))
                .overflow_y_scroll()
                .child(preview),
        )
        .child(muted(tr("不导出备注、关联文件和来源信息。")))
    }

    pub(super) fn report_buttons(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(7.))
            .child(
                button("copy-review", "复制 Markdown", "\u{e8c8}")
                    .on_click(cx.listener(|this, _, w, cx| this.export(false, w, cx))),
            )
            .child(
                primary("save-review", "导出 CSV", "\u{e74e}")
                    .track_focus(&self.dialog_last)
                    .on_click(cx.listener(|this, _, w, cx| this.export(true, w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_order_and_format_are_checked_before_the_dialog_opens() {
        assert!(bounds("", "2026-12-02").is_err());
        assert!(bounds("2026-12-03", "2026-12-02").is_err());
        assert!(bounds("2026-12-03", "2026-12-03").is_ok());
    }
}

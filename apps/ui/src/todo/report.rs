use super::*;
use crate::clipboard::outgoing;
use platform_win::locale::tr;
use std::{
    fs::File,
    io::{ErrorKind, Write},
    path::Path,
};

mod trends;

type Range = (i64, i64, Option<u64>);

pub(super) struct Preview {
    range: Range,
    snapshot: std::sync::Weak<Board>,
    at: i64,
    rows: Option<Arc<[(u64, &'static str)]>>,
    pub scroll: gpui::UniformListScrollHandle,
    show_trends: bool,
    chart: Option<trends::Chart>,
}

impl Preview {
    fn rows(&mut self, board: &Board) -> &Arc<[(u64, &'static str)]> {
        let (from, to, list) = self.range;
        self.rows
            .get_or_insert_with(|| board.review_rows(from, to, self.at, list).into())
    }
}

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
    fn report_range(&self, cx: &App) -> Result<Range, String> {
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
        if self.preview((from, to, list)).rows(&board).is_empty() {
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
                        this.form.review = None;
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

    // Reuse the sorted rows during scrolling and focus changes. A different
    // date range or list should always start at the first matching task.
    fn preview(&mut self, range: Range) -> &mut Preview {
        let snapshot = Arc::downgrade(&self.board);
        let at = self.at;
        let p = self.form.review.get_or_insert_with(|| Preview {
            range,
            snapshot: snapshot.clone(),
            at,
            rows: None,
            scroll: gpui::UniformListScrollHandle::new(),
            show_trends: false,
            chart: None,
        });
        if p.range != range {
            p.range = range;
            p.scroll = gpui::UniformListScrollHandle::new();
            p.rows = None;
            p.chart = None;
        }
        if !p.snapshot.ptr_eq(&snapshot) {
            p.snapshot = snapshot;
            p.rows = None;
            if let Some(chart) = &mut p.chart {
                chart.refresh(&self.board, range);
            }
        }
        // A minute tick can change today's overdue status. It cannot move a
        // creation or completion event, so keep the chart until the data changes.
        if p.at != at {
            p.at = at;
            p.rows = None;
        }
        p
    }

    fn review_row(&self, index: usize, (id, status): (u64, &'static str)) -> Div {
        let c = colors();
        let Some(t) = self.rows.task(&self.board, id) else {
            return div().h(px(24.));
        };
        let ink = match status {
            "已跳过" => c.secondary,
            "已完成" => c.success,
            "已逾期" | "已逾期，仍在等待" => c.danger,
            "可做" => c.link,
            _ => c.warning,
        };
        row()
            .debug_selector(|| format!("review-row-{index}"))
            .w_full()
            .h(px(24.))
            .gap(px(9.))
            .child(text(t.title.clone()).flex_1())
            .child(muted(
                t.done
                    .or(t.due)
                    .map(day)
                    .or(t.plan)
                    .map(format_day)
                    .unwrap_or_default(),
            ))
            .child(muted(tr(status)).text_color(rgb(ink)))
    }

    pub(super) fn report(&mut self, cx: &Context<Self>) -> Div {
        let c = colors();
        let range = self.report_range(cx);
        let today = day(self.at);
        let mut presets = row().gap(px(5.));
        for (i, (days, label)) in [(1, "今天"), (7, "近 7 天"), (30, "近 30 天")]
            .into_iter()
            .enumerate()
        {
            presets = presets.child(
                button(("review-days", i), label, "")
                    .when(
                        range
                            .as_ref()
                            .is_ok_and(|&(from, to, _)| to == today && from == today - days + 1),
                        |d| d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink)),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let today = day(now());
                        input::sync_text(&this.form.date, &format_day(today - days + 1), w, cx);
                        input::sync_text(&this.form.title, &format_day(today), w, cx);
                        this.error = None;
                        cx.notify();
                    })),
            );
        }
        let show_trends = self.form.review.as_ref().is_some_and(|p| p.show_trends);
        let mut tabs = row()
            .gap(px(2.))
            .rounded(edge(8.))
            .bg(rgb(c.canvas))
            .p(px(2.));
        for (trend, name) in [(false, "回顾"), (true, "趋势统计")] {
            let active = trend == show_trends;
            tabs = tabs.child(
                button(("report-tab", usize::from(trend)), name, "")
                    .h(px(28.))
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(active, |b| {
                        b.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = &mut this.form.review {
                            p.show_trends = trend;
                            this.error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut d = column()
            .gap(px(10.))
            .child(presets.child(fill()).child(tabs))
            .child(
                row()
                    .gap(px(9.))
                    .child(tag("开始日期", &self.form.date))
                    .child(tag("结束日期", &self.form.title)),
            )
            .child(self.form_lists(true, cx));
        let selected = match range {
            Err(e) => {
                return d
                    .child(muted(platform_win::locale::tr_error(&e)).text_color(rgb(c.danger)));
            }
            Ok(range) => range,
        };
        let board = self.board.clone();
        let p = self.preview(selected);
        if show_trends {
            let chart = p
                .chart
                .get_or_insert_with(|| trends::Chart::new(&board, selected));
            return d.child(chart.view(cx));
        }
        let rows = p.rows(&board).clone();
        let n = rows.len();
        d = d.child(muted(platform_win::tr_format!(
            "共 {} 项 · 含当前仍在等待或逾期的任务",
            "{} tasks · Includes all waiting and overdue tasks",
            "共 {} 項 · 含目前仍在等待或逾期的任務",
            n
        )));
        let mut preview = div().p(px(10.)).rounded(edge(8.)).bg(rgb(c.canvas));
        if n == 0 {
            preview = preview.child(muted(tr("当前范围暂无任务")));
        } else {
            let owner = cx.weak_entity();
            preview = preview.child(
                gpui::uniform_list("review-list", n, move |range, _, cx| {
                    let Some(owner) = owner.upgrade() else {
                        return Vec::new();
                    };
                    let page = owner.read(cx);
                    range
                        .map(|i| page.review_row(i, rows[i]))
                        .collect::<Vec<_>>()
                })
                .track_scroll(&p.scroll)
                .w_full()
                .h(px(n.min(7) as f32 * 24.)),
            );
        }
        d.child(preview)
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

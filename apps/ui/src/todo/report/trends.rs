//! The trend and the export answer different questions. Render counts and
//! drill-downs from the same buckets, leaving the review's row set untouched.
use super::*;
use gpui::UniformListScrollHandle;
use model::trends::{Bucket, Trends, Unit};
use platform_win::locale::pick;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Metric {
    Created,
    Completed,
    Late,
    Skipped,
}

impl Metric {
    const ALL: [Self; 4] = [Self::Created, Self::Completed, Self::Late, Self::Skipped];

    fn ids(self, bucket: &Bucket) -> &[u64] {
        match self {
            Self::Created => &bucket.created,
            Self::Completed => &bucket.completed,
            Self::Late => &bucket.late,
            Self::Skipped => &bucket.skipped,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Created => pick("新增", "Created", "新增"),
            Self::Completed => pick("完成", "Completed", "完成"),
            Self::Late => pick("逾期完成", "Completed late", "逾期完成"),
            Self::Skipped => pick("跳过", "Skipped", "跳過"),
        }
    }

    fn ink(self) -> u32 {
        let c = colors();
        match self {
            Self::Created => c.link,
            Self::Completed => c.success,
            Self::Late => c.warning,
            Self::Skipped => c.secondary,
        }
    }
}

const DATE_WIDTH: f32 = 102.;
const ROW_HEIGHT: f32 = 28.;

pub(super) struct Chart {
    data: Trends,
    totals: [usize; 4],
    peak: usize,
    detail_rows: usize,
    selected: usize,
    metric: Option<Metric>,
    ids: Vec<u64>,
    periods: UniformListScrollHandle,
    tasks: UniformListScrollHandle,
}

impl Chart {
    pub(super) fn new(board: &Board, range: Range) -> Self {
        let mut chart = Self {
            data: Trends::default(),
            totals: [0; 4],
            peak: 1,
            detail_rows: 1,
            selected: usize::MAX,
            metric: None,
            ids: Vec::new(),
            periods: UniformListScrollHandle::new(),
            tasks: UniformListScrollHandle::new(),
        };
        chart.refresh(board, range);
        chart
    }

    pub(super) fn refresh(&mut self, board: &Board, (from, to, list): Range) {
        self.data = board.trends(from, to, list);
        self.totals = [0; 4];
        self.peak = 1;
        self.detail_rows = 1;
        for bucket in &self.data.buckets {
            let events = bucket.created.len() + bucket.completed.len() + bucket.skipped.len();
            self.detail_rows = self.detail_rows.max(events.min(4));
            for (total, metric) in self.totals.iter_mut().zip(Metric::ALL) {
                let n = metric.ids(bucket).len();
                *total += n;
                self.peak = self.peak.max(n);
            }
        }
        let last = self.data.buckets.len().saturating_sub(1);
        self.select(self.selected.min(last), self.metric);
    }

    fn select(&mut self, index: usize, metric: Option<Metric>) {
        let Some(bucket) = self.data.buckets.get(index) else {
            return;
        };
        self.selected = index;
        self.metric = metric;
        self.tasks = UniformListScrollHandle::new();
        self.ids.clear();
        if let Some(m) = metric {
            self.ids.extend_from_slice(m.ids(bucket));
        } else {
            // A task created and finished on the same day has two events but
            // only one detail row. Late completions are already in completed.
            let mut seen = HashSet::new();
            self.ids.extend(
                bucket
                    .created
                    .iter()
                    .chain(&bucket.completed)
                    .chain(&bucket.skipped)
                    .copied()
                    .filter(|id| seen.insert(*id)),
            );
        }
    }

    fn header(&self) -> Div {
        let unit = match self.data.unit {
            Unit::Day => pick("按日", "Daily", "按日"),
            Unit::Month => pick("按月", "Monthly", "按月"),
            Unit::Year => pick("按年", "Yearly", "按年"),
        };
        let mut head = row().py(px(5.)).child(
            column()
                .w(px(DATE_WIDTH))
                .flex_none()
                .pl(px(8.))
                .child(bold(unit))
                .child(muted(pick("区间合计", "Range total", "區間合計"))),
        );
        for (metric, total) in Metric::ALL.into_iter().zip(self.totals) {
            let label = if metric == Metric::Late {
                pick("其中逾期", "Of those, late", "其中逾期")
            } else {
                metric.label()
            };
            head = head.child(
                column().flex_1().items_center().child(muted(label)).child(
                    bold(total.to_string())
                        .text_size(px(15.))
                        .text_color(rgb(metric.ink())),
                ),
            );
        }
        head
    }

    fn period_row(&self, index: usize, cx: &Context<Page>) -> Div {
        let c = colors();
        let b = &self.data.buckets[index];
        let mut date = format_day(b.from);
        date.truncate(match self.data.unit {
            Unit::Day => 10,
            Unit::Month => 7,
            Unit::Year => 4,
        });
        let selected = self.selected == index;
        let cell = |metric: Option<Metric>, label: String, col: usize| {
            let active = selected && metric == self.metric;
            tap(("trend-value", index * 5 + col), label)
                .h_full()
                .px(px(6.))
                .gap(px(5.))
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .when(active, |d| {
                    d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                })
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let Some(chart) = page.chart_mut() {
                        chart.select(index, metric);
                        cx.notify();
                    }
                }))
        };
        let mut line = row()
            .h(px(ROW_HEIGHT))
            .w_full()
            .when(selected, |d| d.bg(rgb(c.selected).alpha(0.38)))
            .child(
                cell(None, date.clone(), 0)
                    .w(px(DATE_WIDTH))
                    .flex_none()
                    .child(text(date.clone())),
            );
        for (i, metric) in Metric::ALL.into_iter().enumerate() {
            let n = metric.ids(b).len();
            let label = format!("{date} · {} {n}", metric.label());
            line = line.child(
                cell(Some(metric), label, i + 1)
                    .flex_1()
                    .child(
                        div()
                            .flex_1()
                            .h(px(5.))
                            .rounded_full()
                            .bg(rgb(c.divider).alpha(0.5))
                            .when(n > 0, |d| {
                                d.child(
                                    div()
                                        .h_full()
                                        .min_w(px(2.))
                                        .rounded_full()
                                        .w(gpui::relative(n as f32 / self.peak as f32))
                                        .bg(rgb(metric.ink())),
                                )
                            }),
                    )
                    .child(
                        text(n.to_string())
                            .text_right()
                            .w(px(37.))
                            .flex_none()
                            .when(n == 0, |d| d.text_color(rgb(c.secondary))),
                    ),
            );
        }
        line
    }

    fn details(&self, b: &Bucket, cx: &Context<Page>) -> Div {
        let dates = if b.from == b.to {
            format_day(b.from)
        } else {
            format!("{} – {}", format_day(b.from), format_day(b.to))
        };
        let which = self
            .metric
            .map_or_else(|| pick("相关任务", "Tasks", "相關任務"), Metric::label);
        let n = self.ids.len();
        // Keep the date cells still as the user compares metrics, including
        // a transition from a long list to a zero count.
        let body = column().gap(px(4.)).child(
            bold(format!("{dates} · {which} ({n})")).debug_selector(|| format!("trend-count-{n}")),
        );
        let area = div().h(px(self.detail_rows as f32 * 25.)).flex_none();
        if n == 0 {
            return body.child(
                area.child(muted(tr("此项暂无任务")).debug_selector(|| "trend-empty".into())),
            );
        }
        let owner = cx.weak_entity();
        let (from, to) = (b.from, b.to);
        let list = gpui::uniform_list("trend-tasks", n, move |range, _, cx| {
            let Some(owner) = owner.upgrade() else {
                return Vec::new();
            };
            let page = owner.read(cx);
            let Some(chart) = page.form.review.as_ref().and_then(|p| p.chart.as_ref()) else {
                return Vec::new();
            };
            range
                .filter_map(|i| {
                    let id = *chart.ids.get(i)?;
                    let t = page.rows.task(&page.board, id)?;
                    Some(task_row(t, from, to))
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.tasks)
        .w_full()
        .h_full();
        body.child(
            area.when(n > 4, |d| d.on_scroll(|_, _, cx| cx.stop_propagation()))
                .child(list),
        )
    }

    pub(super) fn view(&self, cx: &Context<Page>) -> Div {
        let Some(bucket) = self.data.buckets.get(self.selected) else {
            return muted(tr("此项暂无任务"));
        };
        let n = self.data.buckets.len();
        let owner = cx.weak_entity();
        let list = gpui::uniform_list("trend-periods", n, move |range, _, cx| {
            owner
                .update(cx, |page, cx| {
                    let Some(chart) = page.chart_mut() else {
                        return Vec::new();
                    };
                    range
                        .map(|i| chart.period_row(n - i - 1, cx))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .track_scroll(&self.periods)
        .w_full()
        .h(px(n.min(7) as f32 * ROW_HEIGHT));
        let note = |s| {
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(colors().secondary))
                .child(tr(s))
        };
        column()
            .flex_none()
            .gap(px(7.))
            .child(
                card()
                    .flex_none()
                    .bg(rgb(colors().canvas))
                    .child(self.header())
                    .child(line())
                    .child(
                        div()
                            .when(n > 7, |d| d.on_scroll(|_, _, cx| cx.stop_propagation()))
                            .child(list),
                    ),
            )
            .child(note(
                "点击日期或数字查看任务。复制和导出仍使用完整回顾范围。",
            ))
            .child(self.details(bucket, cx))
            .child(note(
                "趋势按当前清单和状态统计，重复任务按次计。完成数包含逾期完成。",
            ))
    }
}

impl Page {
    /// The footer counts today's completed tasks across the whole board.
    /// The normal report entry point keeps its current-list, seven-day range.
    pub(in crate::todo) fn today_completions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Dialog::Review, w, cx);
        if self.dialog != Some(Dialog::Review) {
            return;
        }
        let today = day(self.at);
        self.form.all_lists = true;
        self.form.list = 0;
        input::sync_text(&self.form.date, &format_day(today), w, cx);
        let range = (today, today, None);
        let mut chart = Chart::new(&self.board, range);
        chart.select(0, Some(Metric::Completed));
        let preview = self.preview(range);
        preview.chart = Some(chart);
        preview.show_trends = true;
        cx.notify();
    }

    fn chart_mut(&mut self) -> Option<&mut Chart> {
        self.form.review.as_mut()?.chart.as_mut()
    }
}

fn task_row(t: &Task, from: i64, to: i64) -> Div {
    let id = t.id;
    let in_period = |minute: &i64| (from..=to).contains(&day(*minute));
    let mut item = row()
        .debug_selector(|| format!("trend-task-{id}"))
        .h(px(25.))
        .w_full()
        .gap(px(8.))
        .child(text(t.title.clone()).flex_1());
    let event = |metric: Metric, minute| {
        let stamp = format_time(minute);
        let time = if from == to {
            &stamp[11..]
        } else {
            &stamp[5..]
        };
        muted(format!("{} {time}", metric.label()))
            .flex_none()
            .text_color(rgb(metric.ink()))
    };
    if let Some(at) = t.created.filter(in_period) {
        item = item.child(event(Metric::Created, at));
    }
    if let Some(done) = t.done.filter(in_period) {
        let m = if t.skipped {
            Metric::Skipped
        } else if t.due.is_some_and(|due| done > due) {
            Metric::Late
        } else {
            Metric::Completed
        };
        item = item.child(event(m, done));
    }
    item
}

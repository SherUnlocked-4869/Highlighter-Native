//! Compare adjacent original markers only. This view never seeks a frame
//! and does not depend on, or modify, the clip timeline.
use super::*;
use platform_win::{locale::pick, tr_format};
use timeline::stamp;

const PAGE: usize = 8;

#[derive(Default)]
pub(super) struct Review {
    visit: Arc<()>,
    page: usize,
    base: Option<usize>,
}

impl Review {
    pub(super) fn baseline(&self, marks: &[u64]) -> Option<(usize, u64)> {
        let i = self.base?;
        Some((i + 1, span(marks, i)?))
    }
}

fn span(marks: &[u64], i: usize) -> Option<u64> {
    let [a, b, ..] = marks.get(i..)? else {
        return None;
    };
    b.checked_sub(*a).filter(|&ms| ms > 0)
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03} s", ms / 1000, ms % 1000)
}

fn difference(ms: u64, base: u64) -> String {
    let sign = match ms.cmp(&base) {
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Less => "−",
    };
    format!("{sign}{}", seconds(ms.abs_diff(base)))
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

impl Page {
    pub(super) fn interval_button(
        &self,
        p: &PlayerState,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let show = p.intervals.is_none();
        let marks = p.markers.clone();
        let label = if show {
            pick("标记间隔", "Intervals", "標記間隔")
        } else {
            pick("收起间隔", "Hide intervals", "收起間隔")
        };
        action_button("marker-intervals", label.into(), false, enabled).when(enabled, |b| {
            b.on_click(cx.listener(move |this, _, _, cx| {
                if this
                    .player
                    .as_ref()
                    .is_some_and(|p| this.can_review_markers(p))
                    && let Some(p) = this.player.as_mut()
                    && Arc::ptr_eq(&marks, &p.markers)
                    && p.intervals.is_none() == show
                {
                    p.intervals = show.then(Review::default);
                    cx.notify();
                }
            }))
        })
    }

    fn interval_mut(&mut self, visit: &Arc<()>) -> Option<&mut Review> {
        self.player
            .as_mut()?
            .intervals
            .as_mut()
            .filter(|r| Arc::ptr_eq(&r.visit, visit))
    }

    pub(super) fn interval_panel(
        &self,
        p: &PlayerState,
        r: &Review,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        let marks = &p.markers;
        let baseline = r.baseline(marks);
        let t = general::colors();
        let mut panel = review_panel().child(note(pick(
            "原片间隔，含已剪片段，录制暂停除外。",
            "Source intervals include removed footage and exclude recording pauses.",
            "原片間隔，含已剪片段，錄製暫停除外。",
        )));
        panel = if let Some((n, ms)) = baseline {
            let t = seconds(ms);
            panel.child(note(tr_format!(
                "基准 #{n} · {t}",
                "Baseline #{n} · {t}",
                "基準 #{n} · {t}"
            )))
        } else {
            panel.child(note(pick(
                "选一段作为基准，查看各段相差多久。",
                "Choose a baseline to compare durations.",
                "選一段作為基準，查看各段相差多久。",
            )))
        };
        for (i, pair) in marks.windows(2).enumerate().skip(PAGE * r.page).take(PAGE) {
            let Some(ms) = span(marks, i) else { continue };
            let selected = r.base == Some(i);
            let id = r.visit.clone();
            let label = if selected {
                pick("取消基准", "Clear baseline", "取消基準")
            } else {
                pick("设为基准", "Use as baseline", "設為基準")
            };
            let button = action_button(("interval-base", i), label.into(), selected, enabled).when(
                enabled,
                |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = this.interval_mut(&id) {
                            r.base = (!selected).then_some(i);
                            cx.notify();
                        }
                    }))
                },
            );
            let line = row()
                .child(note(format!(
                    "#{}   {} → {}",
                    i + 1,
                    stamp(pair[0]),
                    stamp(pair[1])
                )))
                .child(note(seconds(ms)).text_color(gpui::rgb(t.ink)))
                .when_some(baseline, |d, (_, base)| {
                    d.child(
                        note(difference(ms, base))
                            .text_color(gpui::rgb(t.selected_ink))
                            .bg(gpui::rgb(t.selected))
                            .rounded(general::edge(4.))
                            .px_1(),
                    )
                })
                .child(button);
            panel = panel.child(line);
        }
        let pages = marks.len().saturating_sub(1).div_ceil(PAGE);
        if pages > 1 {
            let mut actions = row();
            for (key, label, delta, allowed) in [
                ("interval-prev", "上一页", -1, r.page > 0),
                ("interval-next", "下一页", 1, r.page + 1 < pages),
            ] {
                let id = r.visit.clone();
                actions = actions.child(
                    action_button(key, tr(label).into(), false, enabled && allowed).when(
                        enabled && allowed,
                        |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(r) = this.interval_mut(&id) {
                                    r.page = r.page.saturating_add_signed(delta).min(pages - 1);
                                    cx.notify();
                                }
                            }))
                        },
                    ),
                );
            }
            panel = panel.child(actions.child(note(format!("{} / {pages}", r.page + 1))));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_intervals_include_removed_time_and_have_no_synthetic_first_or_last() {
        let marks = markers::for_source(vec![2000, 5700, 10000, 13200, 15000], 15000);
        let times = (0..=marks.len())
            .filter_map(|i| span(&marks, i))
            .collect::<Vec<_>>();
        assert_eq!(times, [3700, 4300, 3200]);
        assert_eq!(difference(times[1], times[0]), "+0.600 s");
        assert_eq!(difference(times[2], times[0]), "−0.500 s");
        assert_eq!(difference(times[1], times[1]), "0.000 s");
        let mut cut = Timeline::new(15000, None);
        cut.clips = vec![
            host_recording::Clip {
                start: 0,
                end: 7100,
            },
            host_recording::Clip {
                start: 8100,
                end: 15000,
            },
        ];
        assert_eq!(cut.total(), 14000);
        assert_eq!(span(&marks, 1), Some(4300));
    }

    #[test]
    fn no_bad_pair_and_no_subsecond_rounding_even_at_large_timestamps() {
        assert_eq!(span(&[], 0), None);
        assert_eq!(span(&[2], 0), None);
        assert_eq!(span(&[2, 2], 0), None);
        assert_eq!(span(&[2, 1], 0), None);
        assert_eq!(span(&[u64::MAX - 1, u64::MAX], 0), Some(1));
        assert_eq!(difference(u64::MAX - 1, u64::MAX), "−0.001 s");
        let marks: Vec<_> = (0..256).collect();
        assert_eq!((0..256).filter_map(|i| span(&marks, i)).count(), 255);
    }
}

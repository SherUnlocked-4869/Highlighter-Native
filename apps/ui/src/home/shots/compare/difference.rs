//! Opt-in comparison of the exact two revisions held by this panel. Never
//! infer equality from the displayed overviews or keep a second full image.
use super::*;
use gallery::{Difference, Differences};
use platform_win::locale::pick;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Running(Cancel),
    Ready(Differences, usize),
    Failed,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Self::Running(token) = self {
            token.store(true, Ordering::Relaxed);
        }
    }
}

impl State {
    fn begin(&mut self) -> Cancel {
        let token = Arc::new(AtomicBool::new(false));
        *self = Self::Running(token.clone());
        token
    }

    fn finish(&mut self, key: &Cancel, data: Option<Differences>) -> bool {
        if !matches!(self, Self::Running(current) if Arc::ptr_eq(key, current))
            || key.load(Ordering::Relaxed)
        {
            return false;
        }
        *self = match data {
            Some(data) => Self::Ready(data, 0),
            None => Self::Failed,
        };
        true
    }

    pub(super) fn current(&self) -> Option<Difference> {
        match self {
            Self::Ready(map, index) => map.regions.get(*index).copied(),
            _ => None,
        }
    }

    fn step(&mut self, back: bool) -> Option<Difference> {
        let Self::Ready(map, index) = self else {
            return None;
        };
        let n = map.regions.len();
        if n == 0 {
            return None;
        }
        *index = (*index + if back { n - 1 } else { 1 }) % n;
        self.current()
    }
}

impl Pair {
    fn metrics(&self) -> Metrics {
        self.photos
            .as_ref()
            .map(|v| v[self.shown()].metrics.get())
            .unwrap_or_default()
    }

    pub(super) fn clear_differences(&mut self) {
        self.view.release_target(self.metrics());
        self.differences = State::Idle;
    }

    fn reveal_difference(&mut self, change: Difference, first: bool) {
        let metrics = self.metrics();
        self.reset_input();
        self.view.reveal(change.first, metrics, first);
    }

    pub(super) fn next_difference(&mut self, back: bool) -> bool {
        let single = matches!(&self.differences, State::Ready(map, _) if map.total == 1);
        if let Some(change) = self.differences.step(back) {
            self.reveal_difference(change, single);
            return true;
        }
        false
    }
}

impl Gallery {
    fn find_differences(&mut self, cx: &mut Context<Self>) {
        let Some(pair) = self.comparison.as_mut().filter(|p| p.same_size()) else {
            return;
        };
        if matches!(pair.differences, State::Running(_) | State::Ready(..)) {
            pair.clear_differences();
            cx.notify();
            return;
        }
        let Some([a, b]) = &pair.photos else { return };
        let (a, b) = (a.source.clone(), b.source.clone());
        let token = pair.differences.begin();
        cx.spawn(async move |this, cx| {
            let stop = token.clone();
            let result = cx
                .background_spawn(async move { a.differences(&b, || stop.load(Ordering::Relaxed)) })
                .await;
            if token.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |gallery, cx| {
                let Some(pair) = &mut gallery.comparison else {
                    return;
                };
                // Version changes and release both discard this token. Even
                // reopening the exact same revision cannot reuse an old reply.
                if pair.differences.finish(&token, result) {
                    if let Some(change) = pair.differences.current() {
                        pair.reveal_difference(change, true);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn difference_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let text = match &self.comparison.as_ref().unwrap().differences {
            State::Idle => pick("找不同", "Find changes", "找不同"),
            State::Running(_) => pick("取消查找", "Cancel search", "取消尋找"),
            State::Ready(..) => pick("结束查找", "End search", "結束尋找"),
            State::Failed => pick("重试查找", "Retry search", "重試尋找"),
        };
        action_button("compare-find", text.into(), false, true).on_click(cx.listener(
            |this, _, w, cx| {
                w.focus(&this.focus, cx);
                this.find_differences(cx);
            },
        ))
    }

    pub(super) fn difference_status(&self, cx: &Context<Self>) -> Option<Div> {
        let pair = self.comparison.as_ref()?;
        let row = div().flex().flex_none().items_center().gap_2().flex_wrap();
        Some(match &pair.differences {
            State::Idle => return None,
            State::Running(_) => row.child(note(pick(
                "正在逐行比较原尺寸成品…",
                "Comparing full-resolution images…",
                "正在逐行比對原尺寸成品…",
            ))),
            State::Failed => row.child(
                note(pick(
                    "无法完成比较，请检查版本或重新选择截图。",
                    "Comparison failed. Check the versions or select the images again.",
                    "無法完成比對，請檢查版本或重新選取截圖。",
                ))
                .text_color(rgb(0xb34821)),
            ),
            State::Ready(map, _) if map.total == 0 => row.child(note(pick(
                "两张成品在白底上的可见像素相同。",
                "The visible pixels match on a white background.",
                "兩張成品在白底上的可見像素相同。",
            ))),
            State::Ready(map, index) => {
                let count = map.regions.len();
                let [x, y] = pair.differences.current()?.first;
                let jump = |id: &'static str, name: &'static str, back: bool| {
                    let key = if back { "Shift+F3" } else { "F3" };
                    action_button(id, name.into(), false, true)
                        .aria_label(format!("{name} · {key}"))
                        .h(px(26.))
                        .px(px(9.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(p) = &mut this.comparison
                                && p.next_difference(back)
                            {
                                w.focus(&this.focus, cx);
                                cx.notify();
                            }
                        }))
                };
                let caption = if count < map.total {
                    tr_format!(
                        "共 {} 处，仅定位前 {} 处",
                        "{} changes. Showing the first {}.",
                        "共 {} 處，僅定位前 {} 處",
                        map.total,
                        count
                    )
                } else {
                    pick(
                        "相邻 16 × 16 块合并，橙框标出变化像素",
                        "Adjacent 16 × 16 blocks grouped. Orange marks a changed pixel.",
                        "相鄰 16 × 16 區塊合併，橘框標示變化像素",
                    )
                    .to_owned()
                };
                row.when(count > 1, |d| {
                    d.child(jump(
                        "compare-before",
                        pick("上一处", "Previous", "上一處"),
                        true,
                    ))
                })
                .child(note(format!("{} / {count}", index + 1)))
                .child(jump(
                    "compare-after",
                    if count == 1 {
                        pick("定位此处", "Return to change", "定位此處")
                    } else {
                        pick("下一处", "Next", "下一處")
                    },
                    false,
                ))
                .child(note(format!("X {x}   Y {y}")))
                .child(note(caption))
            }
        })
    }
}

pub(super) fn paint(w: &mut Window, layout: &geometry::Layout, change: Difference) {
    let [x, y, width, height] = change.rect;
    let region = layout.crop(Crop(x, y, width, height)).dilate(px(4.));
    let [x, y] = change.first;
    let pixel = layout.crop(Crop(x, y, 1, 1)).dilate(px(8.));
    // Outline only the current region. The first actual changed pixel remains
    // visible inside the marker, even when the region exceeds the viewport.
    for (bounds, ink) in [(region, 0x1669be), (pixel, 0xe25410)] {
        w.paint_quad(
            gpui::outline(bounds.dilate(px(1.)), rgb(0xffffff), Default::default())
                .border_widths(px(4.)),
        );
        w.paint_quad(gpui::outline(bounds, rgb(ink), Default::default()).border_widths(px(2.)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> Differences {
        Differences {
            total: n,
            regions: (0..n as u32)
                .map(|i| Difference {
                    rect: [i * 32, 0, 16, 16],
                    first: [i * 32 + 1, 3],
                })
                .collect(),
        }
    }

    #[test]
    fn releasing_or_switching_the_pair_cancels_work_and_rejects_late_replies() {
        let mut state = State::Idle;
        let previous = state.begin();
        let current = state.begin();
        assert!(previous.load(Ordering::Relaxed));
        assert!(!state.finish(&previous, Some(data(1))));
        assert!(state.current().is_none());
        assert!(!current.load(Ordering::Relaxed));
        state = State::Idle;
        assert!(current.load(Ordering::Relaxed));
        assert!(!state.finish(&current, Some(data(0))));
        let closing = state.begin();
        drop(state);
        assert!(closing.load(Ordering::Relaxed));
    }

    #[test]
    fn errors_and_no_changes_are_distinct_and_only_real_targets_navigate() {
        let mut state = State::Idle;
        let key = state.begin();
        assert!(state.finish(&key, None));
        assert!(matches!(state, State::Failed));
        for n in [0, 1] {
            let key = state.begin();
            assert!(state.finish(&key, Some(data(n))));
            assert!(matches!(state, State::Ready(..)));
            assert_eq!(state.current().is_some(), n == 1);
            assert_eq!(state.step(false).is_some(), n == 1);
        }
        let key = state.begin();
        assert!(state.finish(&key, Some(data(3))));
        assert_eq!(state.current().unwrap().first, [1, 3]);
        assert_eq!(state.step(true).unwrap().first, [65, 3]);
        assert_eq!(state.step(false).unwrap().first, [1, 3]);
        assert_eq!(state.step(false).unwrap().first, [33, 3]);
    }
}

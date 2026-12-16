//! Search and recognition stay dormant until explicitly requested. Only
//! record IDs queue up. The worker frees one image before opening the next.
use super::*;
use gallery::Ocr;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct State {
    pub(super) disabled: Option<&'static str>,
    pub(super) hits: HashSet<String>,
    pub(super) searching: bool,
    cancel: Arc<AtomicBool>,
    pending: HashSet<String>,
    jobs: VecDeque<String>,
    running: bool,
}
impl State {
    pub(super) fn cancel_search(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.searching = false;
    }
    pub(super) fn can_request(&self, item: &Item) -> bool {
        item.ocr.missing() && !self.queued(item)
    }
    pub(super) fn queued(&self, item: &Item) -> bool {
        self.pending.contains(item.id())
    }
    pub(super) fn label(&self, item: &Item) -> String {
        if self.pending.contains(item.id()) {
            return "识别中…".into();
        }
        match item.ocr {
            Ocr::Missing => "未识别".into(),
            Ocr::Failed => "识别失败".into(),
            Ocr::Empty => "已识别 · 无文字".into(),
            Ocr::Done(n) => format!("已识别 {n} 字"),
        }
    }
    pub(super) fn progress(&self, items: &[Item]) -> Option<(String, bool)> {
        if !self.pending.is_empty() {
            return Some((
                format!("正在识别图中文字 · 待处理 {} 条", self.pending.len()),
                false,
            ));
        }
        let n = items.iter().filter(|i| i.ocr.missing()).count();
        if n == 0 {
            return None;
        }
        let mut label = format!("{n} 条截图还没有文字索引");
        if let Some(reason) = self.disabled {
            label.push_str(" · ");
            label.push_str(reason);
        }
        Some((label, self.disabled.is_none()))
    }
}

impl Gallery {
    pub(super) fn search_ocr(&mut self, cx: &mut Context<Self>) {
        self.index.cancel_search();
        self.index.hits.clear();
        if self.search.is_empty() || !self.items.iter().any(|i| matches!(i.ocr, Ocr::Done(_))) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.index.cancel = cancel.clone();
        self.index.searching = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(160))
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Ok((query, items)) = this.update(cx, |this, _| {
                (
                    this.search.clone(),
                    this.items
                        .iter()
                        .filter(|i| matches!(i.ocr, Ocr::Done(_)))
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            }) else {
                return;
            };
            let stop = cancel.clone();
            let hits = cx
                .background_spawn(async move {
                    items
                        .into_iter()
                        .take_while(|_| !stop.load(Ordering::Relaxed))
                        .filter(|i| i.matches_ocr(&query))
                        .map(|i| i.id().to_owned())
                        .collect::<Vec<_>>()
                })
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.index.searching = false;
                this.index.hits.extend(hits);
                this.filter_items(false);
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn enqueue_ocr(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(reason) = self.index.disabled {
            self.message = reason.into();
            cx.notify();
            return;
        }
        let mut count = 0;
        for item in &self.items {
            if id.is_none_or(|wanted| wanted == item.id()) && self.index.can_request(item) {
                self.index.jobs.push_back(item.id().to_owned());
                self.index.pending.insert(item.id().to_owned());
                count += 1;
            }
        }
        self.message = if count == 0 {
            "没有需要识别的截图".into()
        } else if id.is_some() {
            "已开始识别图中文字".into()
        } else {
            format!("已加入 {count} 项文字识别")
        };
        self.next_ocr(cx);
        cx.notify();
    }
    fn next_ocr(&mut self, cx: &mut Context<Self>) {
        if self.index.running {
            return;
        }
        while let Some(id) = self.index.jobs.pop_front() {
            let Some(mut item) = self
                .items
                .iter()
                .find(|i| i.id() == id && i.ocr.missing())
                .cloned()
            else {
                self.index.pending.remove(&id);
                continue;
            };
            self.index.running = true;
            cx.spawn(async move |this, cx| {
                if this.upgrade().is_none() {
                    return;
                }
                let (status, result, disabled) = cx
                    .background_spawn(async move {
                        let result = item.index_text();
                        (item.ocr, result, gallery::index_access().err())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.index.running = false;
                    this.index.pending.remove(&id);
                    this.index.disabled = disabled;
                    if let Some(current) = this.items.iter_mut().find(|i| i.id() == id) {
                        current.ocr = status;
                        match result {
                            Ok(text) if gallery::matches_text(&text, &this.search) => {
                                this.index.hits.insert(id);
                                this.filter_items(false);
                            }
                            Ok(_) => {}
                            Err(e) => this.message = e.into(),
                        }
                    }
                    if disabled.is_some() {
                        this.index.jobs.clear();
                        this.index.pending.clear();
                    }
                    if this.index.pending.is_empty()
                        && (this.message.starts_with("已加入 ")
                            || this.message == "已开始识别图中文字")
                    {
                        this.message.clear();
                    }
                    this.next_ocr(cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
    }
}

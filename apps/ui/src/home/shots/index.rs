//! Search and recognition stay dormant until explicitly requested. Only
//! record IDs queue up. The worker frees one image before opening the next.
use super::*;
use gallery::Ocr;
use std::sync::atomic::{AtomicBool, Ordering};
mod inspection;

#[derive(Default)]
pub(super) struct State {
    pub(super) disabled: Option<&'static str>,
    pub(super) hits: HashSet<u64>,
    pub(super) incomplete: bool,
    previous: Option<gallery::OcrSearch>,
    pub(super) searching: bool,
    cancel: Arc<AtomicBool>,
    stop_ocr: Arc<AtomicBool>,
    pending: HashSet<String>,
    jobs: VecDeque<String>,
    running: bool,
    inspection: Option<inspection::Panel>,
    // Never identify a transient status by a translated prefix.
    queued_message: Option<String>,
    // A batch may finish while an unrelated export or review needs its own
    // message. Keep the latest error with the exact failing image instead.
    pub(super) failed_job: Option<(u64, &'static str)>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.cancel_search();
        self.stop_ocr.store(true, Ordering::Release);
    }
}
impl State {
    pub(super) fn reconcile_queue(&mut self, items: &[Item], previous: &HashMap<&str, &Item>) {
        if self.jobs.is_empty() {
            return;
        }
        let unchanged: HashSet<_> = items
            .iter()
            .filter(|i| {
                previous
                    .get(i.document_id())
                    .is_some_and(|old| i.same_file(old))
            })
            .map(Item::id)
            .collect();
        self.jobs.retain(|id| {
            if unchanged.contains(id.as_str()) {
                return true;
            }
            self.pending.remove(id);
            false
        });
    }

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
    pub(super) fn job_error(&self, items: &[Item]) -> Option<String> {
        let (token, reason) = self.failed_job?;
        let item = items.iter().find(|i| i.thumbnail_token() == token)?;
        Some(format!(
            "{} · {} · {}",
            item.date,
            tr("识别失败"),
            platform_win::locale::tr_error(reason)
        ))
    }
    pub(super) fn label(&self, item: &Item) -> String {
        if self.pending.contains(item.id()) {
            return tr("识别中…").into();
        }
        let status: String = match item.ocr {
            Ocr::Missing => tr("未识别").into(),
            Ocr::Failed => tr("识别失败").into(),
            Ocr::Empty => tr("已识别 · 无文字").into(),
            Ocr::Done(n) => {
                platform_win::tr_format!("已索引 {n} 单位", "{n} units", "已索引 {n} 單位")
            }
        };
        inspection::badge(status, item.ocr, item.ocr_scope)
    }
    pub(super) fn progress(&self, items: &[Item]) -> Option<(String, bool)> {
        if !self.pending.is_empty() {
            return Some((
                platform_win::tr_format!(
                    "正在识别图中文字 · 待处理 {} 条",
                    "Recognizing text · {} pending",
                    "正在辨識圖中文字 · 待處理 {} 筆",
                    self.pending.len()
                ),
                false,
            ));
        }
        let n = items.iter().filter(|i| i.ocr.missing()).count();
        if n == 0 {
            return None;
        }
        let mut label = platform_win::tr_format!(
            "{n} 条截图还没有文字索引",
            "{n} captures without a text index",
            "{n} 筆截圖還沒有文字索引"
        );
        if let Some(reason) = self.disabled {
            label.push_str(" · ");
            label.push_str(&platform_win::locale::tr_error(reason));
        }
        Some((label, self.disabled.is_none()))
    }
}

impl Gallery {
    pub(super) fn search_ocr(&mut self, cx: &mut Context<Self>) {
        self.index.cancel_search();
        self.index.incomplete = false;
        let previous = self.index.previous.take();
        let live: HashSet<_> = self
            .items
            .iter()
            .filter(|i| matches!(i.ocr, Ocr::Done(_)))
            .map(Item::ocr_token)
            .collect();
        self.index.hits.retain(|id| live.contains(id));
        if self.search.is_empty() || live.is_empty() {
            self.index.hits.clear();
            return;
        }
        let query = self.search.clone();
        let delay = gallery::OcrSearch::delay_ms(previous.as_ref(), &query, &self.items);
        let cancel = Arc::new(AtomicBool::new(false));
        self.index.cancel = cancel.clone();
        self.index.searching = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay))
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let Ok(items) = this.update(cx, |this, _| {
                this.items
                    .iter()
                    .filter(|i| live.contains(&i.ocr_token()))
                    .cloned()
                    .collect::<Vec<_>>()
            }) else {
                return;
            };
            let stop = cancel.clone();
            let result = cx
                .background_spawn(
                    async move { gallery::OcrSearch::run(&items, query, previous, &stop) },
                )
                .await;
            let Some(result) = result else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if cancel.load(Ordering::Acquire) || !Arc::ptr_eq(&cancel, &this.index.cancel) {
                    return;
                }
                this.index.searching = false;
                this.index.incomplete = result.partial();
                // Preserve records recognized in the meantime. Every refresh
                // cancels the pass and starts a new one for that snapshot.
                this.index.hits.retain(|id| !live.contains(id));
                this.index.hits.extend(result.hits());
                this.index.previous = Some(result);
                this.filter_items(false);
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn enqueue_ocr(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.busy || self.review_active() {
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
            platform_win::tr_format!(
                "已加入 {count} 项文字识别",
                "Queued {count} recognition jobs",
                "已加入 {count} 項文字辨識"
            )
        };
        if count > 0 {
            self.index.failed_job = None;
        }
        self.index.queued_message = (count > 0).then(|| self.message.clone());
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
            let stop = self.index.stop_ocr.clone();
            cx.spawn(async move |this, cx| {
                if this.upgrade().is_none() {
                    return;
                }
                let (item, result, disabled) = cx
                    .background_spawn(async move {
                        let result = item.index_text(&stop);
                        (item, result, gallery::index_access().err())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.index.running = false;
                    this.index.pending.remove(&id);
                    this.index.disabled = disabled;
                    if let Some(current) = this.items.iter_mut().find(|i| i.same_file(&item)) {
                        current.ocr = item.ocr;
                        current.ocr_scope = item.ocr_scope;
                        this.refresh_pending |= this.loading;
                        match result {
                            Ok(text) if !this.search.is_empty() => {
                                let token = current.ocr_token();
                                if gallery::matches_text(&text, &this.search) {
                                    this.index.hits.insert(token);
                                } else {
                                    this.index.hits.remove(&token);
                                }
                                this.index.previous = None;
                                this.filter_items(false);
                            }
                            Ok(_) => {}
                            Err(e) => this.index.failed_job = Some((item.thumbnail_token(), e)),
                        }
                    }
                    if disabled.is_some() {
                        this.index.jobs.clear();
                        this.index.pending.clear();
                    }
                    if this.index.pending.is_empty()
                        && this.index.queued_message.take().as_ref() == Some(&this.message)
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

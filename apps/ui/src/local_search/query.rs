//! Keep one blocking Everything operation in flight. Each edit supersedes
//! the queued request and invalidates every result and row action from an
//! older revision. A partial result can coexist with a disconnected status.
use super::{Context, Rc, Search, search, search_settings, tr};
use gpui::prelude::*;
use highlighter_host::local_search::QueryResult;
use std::time::{Duration, Instant};

struct PendingQuery {
    seq: u64,
    previous: Option<String>,
    limit: usize,
    ready_at: Instant,
}

#[derive(Default)]
pub(super) struct Queries {
    revision: u64,
    pending: Option<PendingQuery>,
    worker: Option<gpui::Task<()>>,
}

impl Queries {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pending = None;
        // An IPC already in progress must finish before the next one starts.
    }

    fn replace(&mut self, enabled: bool, debounced: bool, previous: Option<String>, limit: usize) {
        self.invalidate();
        self.pending = enabled.then(|| PendingQuery {
            seq: self.revision,
            previous,
            limit,
            ready_at: Instant::now() + Duration::from_millis(if debounced { 60 } else { 0 }),
        });
    }
}

fn translate_search_error(message: &str) -> String {
    if let Some(rest) = message.strip_prefix("Everything 查询失败：") {
        return platform_win::tr_format!(
            "查询失败：{rest}",
            "Query failed: {rest}",
            "查詢失敗：{rest}"
        );
    }
    if message.starts_with("Everything 返回了无法解析的结果：") {
        return tr("查询失败").to_owned();
    }
    platform_win::locale::tr_error(message)
}

impl Search {
    pub(super) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.status_busy { return; }
        self.status_busy = true;
        self.status = None;
        cx.notify();
        let bundled_enabled = self.settings.use_bundled_everything;
        self.status_task = Some(cx.spawn(async move |this, cx| {
            let start = Instant::now();
            loop {
                let status = cx.background_spawn(async { search::status() }).await;
                let retry = !status.ready() && start.elapsed() < Duration::from_secs(30)
                    && (status.running || (bundled_enabled && status.bundled_available
                        && start.elapsed() < Duration::from_secs(8)));
                if this.update(cx, |this, cx| {
                    let recovered = status.ready() && this.retry_query && !this.searching;
                    this.status = Some(status);
                    this.status_busy = retry;
                    if recovered && !this.keyword.trim().is_empty() { this.start_query(false, cx); }
                    cx.notify();
                }).is_err() || !retry { break; }
                cx.background_executor().timer(Duration::from_millis(800)).await;
            }
        }));
    }

    pub(super) fn start_query(&mut self, debounced: bool, cx: &mut Context<Self>) {
        self.query_preserving(debounced, false, cx);
    }

    fn clear_results(&mut self) {
        self.results = Rc::default();
        self.result_keyword = None;
        self.total = 0;
        self.visible = 0;
        self.active = None;
    }

    pub(super) fn query_preserving(&mut self, debounced: bool, keep: bool, cx: &mut Context<Self>) {
        let previous = self.active.filter(|_| keep)
            .and_then(|i| self.results.get(i)).map(|item| item.full_path.clone());
        let limit = if keep { self.visible.max(search_settings::PAGE_SIZE) }
            else { search_settings::PAGE_SIZE };
        self.close_preview(cx);
        self.error = None;
        self.notice = None;
        self.press = None;
        self.suppress_click = false;
        self.searching = !self.keyword.trim().is_empty();
        // Keep the last complete view (including its highlights and count)
        // until we can replace it in one frame. Clearing the input is immediate.
        if !self.searching {
            self.clear_results();
        }
        self.resume_query = false;
        self.retry_query = false;
        self.queries.replace(self.searching, debounced, previous, limit);
        cx.notify();
        // A blocking IPC call cannot be cancelled by dropping a task. Keep at
        // most one in flight and replace the queued request on each edit.
        if !self.searching || self.queries.worker.is_some() { return; }
        self.queries.worker = Some(cx.spawn(async move |this, cx| {
            while let Ok(Some(job)) = this.update(cx, |this, _| this.queries.pending.take()) {
                let wait = job.ready_at.saturating_duration_since(Instant::now());
                if !wait.is_zero() { cx.background_executor().timer(wait).await; }
                let Ok(Some((specs, sort))) = this.read_with(cx, |this, _| {
                    (job.seq == this.queries.revision).then(|| {
                        let sort = this.settings.sort_mode.clone();
                        (search::plan_search(&this.keyword, &this.current_rule(), this.settings.match_path,
                            this.settings.max_results, &sort), sort)
                    })
                }) else { continue };
                let mut batches: Vec<QueryResult> = Vec::new();
                let mut error = None;
                let mut live = None;
                let mut disconnected = None;
                for spec in specs {
                    match cx.background_spawn(async move { search::query_with_status(spec) }).await {
                        Ok((result, status)) => {
                            if status.is_some() { live = status; }
                            batches.push(result);
                        }
                        Err(failure) => {
                            error = Some(translate_search_error(&failure.message));
                            if matches!(failure.code, "communication" | "not-running" | "ipc") {
                                disconnected = Some(failure.code);
                                break;
                            }
                        }
                    }
                    if this.read_with(cx, |this, _| this.queries.revision).ok() != Some(job.seq) { break; }
                }
                if this.read_with(cx, |this, _| this.queries.revision).ok() != Some(job.seq) { continue; }
                let merged = if batches.is_empty() { None } else {
                    Some(cx.background_spawn(async move { search::merge_results(batches, &sort) }).await)
                };
                let _ = this.update(cx, |this, cx| {
                    if this.queries.revision != job.seq { return; }
                    this.searching = false;
                    this.retry_query = disconnected.is_some();
                    if let Some(code) = disconnected {
                        // A failed path batch is still a connection failure even
                        // when a name batch has already produced usable rows.
                        if let Some(status) = &mut this.status {
                            status.running = code != "not-running";
                            status.query_answered = false;
                        }
                    } else if let Some(status) = live {
                        // A real reply supersedes the earlier startup check.
                        if status.ready() {
                            this.status_task = None;
                            this.status_busy = false;
                        }
                        this.status = Some(status);
                    }
                    // Space can reopen a previous result during an IPC query.
                    this.close_preview(cx);
                    if let Some(merged) = merged {
                        this.results = Rc::new(merged.items);
                        this.result_keyword = Some(this.keyword.clone());
                        this.total = merged.total;
                        this.visible = this.results.len().min(job.limit);
                        this.active = job.previous.as_ref().and_then(|path| {
                            this.results.iter().take(this.visible).position(|item| &item.full_path == path)
                        });
                        this.scroll.scroll_to_item(this.active.unwrap_or(0), gpui::ScrollStrategy::Nearest);
                        this.error = error;
                    } else {
                        this.clear_results();
                        this.error = Some(error.unwrap_or_else(|| tr("查询失败").to_owned()));
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, _| this.queries.worker = None);
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_replaces_the_pending_job_and_retains_only_the_latest_selection() {
        let mut queries = Queries::default();
        let start = Instant::now();
        queries.replace(true, true, None, 30);
        let first = queries.pending.take().unwrap();
        assert!(first.ready_at >= start + Duration::from_millis(60));
        for i in 1..=50 {
            queries.replace(true, false, Some(i.to_string()), 60);
        }
        let last = queries.pending.take().unwrap();
        assert_ne!(first.seq, queries.revision());
        assert_eq!(last.seq, queries.revision());
        assert_eq!(last.previous.as_deref(), Some("50"));
        assert_eq!(last.limit, 60);
        assert!(last.ready_at <= Instant::now());
        assert!(queries.pending.is_none());
    }

    #[test]
    fn dismiss_and_clear_invalidate_both_outstanding_and_queued_requests() {
        let mut queries = Queries::default();
        for clear in [false, true] {
            queries.replace(true, false, None, 30);
            let first = queries.pending.take().unwrap();
            queries.replace(true, true, None, 30);
            let queued = queries.revision();
            if clear {
                queries.replace(false, true, None, 30);
            } else {
                queries.invalidate();
            }
            assert!(queries.pending.is_none());
            assert_ne!(first.seq, queries.revision());
            assert_ne!(queued, queries.revision());
        }
    }
}

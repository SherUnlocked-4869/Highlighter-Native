//! Keep one blocking Everything operation in flight. Each edit supersedes
//! the queued request and invalidates every result and row action from an
//! older revision. A partial result can coexist with a disconnected status.
use super::{Context, Rc, Search, search, search_settings, tr};
use gpui::prelude::*;
use highlighter_host::local_search::{CachePolicy, QueryResult};
use std::time::{Duration, Instant};

struct PendingQuery {
    seq: u64,
    previous: Option<String>,
    limit: usize,
    ready_at: Instant,
    policy: CachePolicy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Typing,
    Normal,
    Refresh,
}

#[derive(Default)]
pub(super) struct Queries {
    revision: u64,
    pending: Option<PendingQuery>,
    worker: Option<gpui::Task<()>>,
    // Once a selected path disappears even a second refresh may not turn a
    // subsequent Enter into permission to open an unrelated first result.
    selection_lost: bool,
    // Windows counts clicks by time and coordinates, even across a refresh.
    first_click: Option<usize>,
}

impl Queries {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pending = None;
        self.first_click = None;
        // An IPC already in progress must finish before the next one starts.
    }

    fn replace(&mut self, enabled: bool, mode: Mode, previous: Option<String>, limit: usize) {
        self.invalidate();
        self.pending = enabled.then(|| PendingQuery {
            seq: self.revision,
            previous,
            limit,
            ready_at: Instant::now() + Duration::from_millis(if mode == Mode::Typing { 60 } else { 0 }),
            policy: if mode == Mode::Refresh { CachePolicy::Refresh } else { CachePolicy::Recent },
        });
    }

    pub(super) fn selected(&mut self) {
        self.selection_lost = false;
    }

    pub(super) fn cancel_click(&mut self) {
        self.first_click = None;
    }

    pub(super) fn click_opens(&mut self, index: usize, active: Option<usize>, double: bool) -> bool {
        let open = double && self.first_click == Some(index) && active == Some(index);
        self.first_click = (!open).then_some(index);
        open
    }

    pub(super) fn enter(&self, active: Option<usize>, len: usize) -> Option<usize> {
        active.or_else(|| (!self.selection_lost && len > 0).then_some(0))
    }

    fn restore<'a>(&mut self, previous: Option<&str>, mut paths: impl Iterator<Item = &'a str>) -> Option<usize> {
        let path = previous?;
        let index = paths.position(|item| item == path);
        self.selection_lost = index.is_none();
        index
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
    pub(super) fn begin_status_check(&mut self, cx: &mut Context<Self>) -> bool {
        if self.status_busy {
            return false;
        }
        // Keep the last answer visible while a warm check is still quick.
        // Busy state and recheck availability update independently of this hint.
        self.status_busy = true;
        self.status_wait = Some(Default::default());
        cx.notify();
        true
    }

    pub(super) fn accept_status(
        &mut self,
        status: search::Status,
        retry: bool,
        cx: &mut Context<Self>,
    ) {
        let recovered = status.ready() && self.retry_query && !self.searching;
        let changed = self.status_wait.take().is_some()
            || self.status_busy != retry
            || self.status.as_ref() != Some(&status);
        self.status = Some(status);
        self.status_busy = retry;
        if recovered && !self.keyword.trim().is_empty() {
            self.enqueue(Mode::Refresh, true, cx);
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if !self.begin_status_check(cx) {
            return;
        }
        let bundled_enabled = self.settings.use_bundled_everything;
        self.status_task = Some(cx.spawn(async move |this, cx| {
            let start = Instant::now();
            loop {
                let status = cx.background_spawn(async { search::status() }).await;
                let retry = !status.ready() && start.elapsed() < Duration::from_secs(30)
                    && (status.running || (bundled_enabled && status.bundled_available
                        && start.elapsed() < Duration::from_secs(8)));
                if this
                    .update(cx, |this, cx| this.accept_status(status, retry, cx))
                    .is_err()
                    || !retry
                {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(800)).await;
            }
        }));
    }

    pub(super) fn start_query(&mut self, debounced: bool, cx: &mut Context<Self>) {
        self.enqueue(if debounced { Mode::Typing } else { Mode::Normal }, false, cx);
    }

    pub(super) fn refresh_results(&mut self, cx: &mut Context<Self>) {
        if self.input.read(cx).composing() {
            return;
        }
        if !self.status.as_ref().is_some_and(search::Status::ready) || self.keyword.trim().is_empty() {
            self.refresh_status(cx);
        }
        if !self.keyword.trim().is_empty() {
            self.enqueue(Mode::Refresh, true, cx);
        }
    }

    pub(super) fn query_preserving(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.enqueue(if refresh { Mode::Refresh } else { Mode::Normal }, true, cx);
    }

    fn clear_results(&mut self) {
        self.results = Rc::default();
        self.result_keyword = None;
        self.total = 0;
        self.visible = 0;
        self.active = None;
    }

    fn enqueue(&mut self, mode: Mode, keep: bool, cx: &mut Context<Self>) {
        if !keep { self.queries.selected(); }
        let previous = self.active.filter(|_| keep && self.result_keyword.as_ref() == Some(&self.keyword))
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
        self.retry_query = false;
        self.queries.replace(self.searching, mode, previous, limit);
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
                // Capture on the UI thread before dispatch, not when the
                // background job eventually gets an executor slot.
                let generation = search::CacheGeneration::current();
                for spec in specs {
                    let policy = job.policy;
                    match cx.background_spawn(async move {
                        search::query_with_generation(spec, policy, generation)
                    }).await {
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
                        this.status_wait = None;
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
                        this.active = this.queries.restore(job.previous.as_deref(),
                            this.results.iter().map(|item| item.full_path.as_str()));
                        this.visible = this.results.len().min(job.limit.max(this.active.map_or(0, |i| i + 1)));
                        if this.queries.selection_lost {
                            this.notice = Some(platform_win::locale::pick(
                                "原选中项已不在结果中，请重新选择",
                                "The selected item is no longer listed. Select a result to open it.",
                                "原選取項目已不在結果中，請重新選擇",
                            ).to_owned());
                        }
                        this.scroll.scroll_to_item(this.active.unwrap_or(0), gpui::ScrollStrategy::Nearest);
                        this.error = error;
                    } else {
                        this.queries.selection_lost |= job.previous.is_some();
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
        queries.replace(true, Mode::Typing, None, 30);
        let first = queries.pending.take().unwrap();
        assert!(first.ready_at >= start + Duration::from_millis(60));
        for i in 1..=50 {
            queries.replace(true, Mode::Normal, Some(i.to_string()), 60);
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
    fn a_button_between_row_clicks_disarms_double_click_to_open() {
        let mut q = Queries::default();
        assert!(!q.click_opens(1, Some(1), false));
        q.cancel_click();
        assert!(!q.click_opens(1, Some(1), true));
    }

    #[test]
    fn dismiss_and_clear_invalidate_both_outstanding_and_queued_requests() {
        let mut queries = Queries::default();
        for clear in [false, true] {
            queries.replace(true, Mode::Normal, None, 30);
            let first = queries.pending.take().unwrap();
            queries.replace(true, Mode::Typing, None, 30);
            let queued = queries.revision();
            if clear {
                queries.replace(false, Mode::Typing, None, 30);
            } else {
                queries.invalidate();
            }
            assert!(queries.pending.is_none());
            assert_ne!(first.seq, queries.revision());
            assert_ne!(queued, queries.revision());
        }
    }

    #[test]
    fn refresh_uses_live_batches_and_a_new_edit_replaces_it() {
        let mut q = Queries::default();
        q.replace(true, Mode::Refresh, Some("a.txt".into()), 30);
        let request = q.pending.take().unwrap();
        assert_eq!(request.policy, CachePolicy::Refresh);
        assert!(request.ready_at <= Instant::now());
        q.replace(true, Mode::Typing, None, 30);
        assert_ne!(q.revision(), request.seq);
        assert_eq!(q.pending.unwrap().policy, CachePolicy::Recent);
    }

    #[test]
    fn both_clicks_must_select_the_same_row_of_the_same_result() {
        let mut q = Queries::default();
        assert!(!q.click_opens(0, None, false));
        q.replace(true, Mode::Refresh, Some("a.txt".into()), 30);
        // Even a restored row cannot complete a gesture from the previous view.
        assert!(!q.click_opens(0, Some(0), true));
        assert!(!q.click_opens(1, Some(0), true));
        assert!(!q.click_opens(1, Some(2), true));
        assert!(q.click_opens(1, Some(1), true));
        assert!(!q.click_opens(1, Some(1), true));
        q.invalidate();
        assert!(!q.click_opens(1, None, true));
        assert!(!q.click_opens(1, Some(1), false));
        assert!(q.click_opens(1, Some(1), true));
    }

    #[test]
    fn disappeared_selection_never_opens_an_unrelated_first_row() {
        let mut q = Queries::default();
        assert_eq!(q.enter(None, 1), Some(0));
        let active = q.restore(Some("a/demo.txt"), ["b/demo.txt", "a/demo.txt"].into_iter());
        assert_eq!(q.enter(active, 2), Some(1));
        assert_eq!(q.restore(Some("a/demo.txt"), ["b/demo.txt"].into_iter()), None);
        assert_eq!(q.enter(None, 1), None);
        q.restore(None, ["b/demo.txt"].into_iter());
        assert_eq!(q.enter(None, 1), None);
        q.selected();
        assert_eq!(q.enter(Some(1), 2), Some(1));
        assert_eq!(q.enter(None, 0), None);
    }
}

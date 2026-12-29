//! Search the immutable text/file originals on demand. One cancellable scan
//! holds at most one decrypted record and one page window of short fragments.
use super::*;
use grid::Hit;
#[cfg(test)]
mod tests;
use history::archive::{Record, SearchMask, Watch};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

struct Job {
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
struct Results {
    ids: HashSet<usize>,
    hits: HashMap<usize, Hit>,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Scan {
    pub(super) move_after: Option<isize>,
    query: String,
    revision: u64,
    scope: Option<(Category, bool)>,
    metadata: filters::Scope,
    watch: Option<Watch>,
    previous: Option<usize>,
    detail: Option<usize>,
    pub(super) retained: Option<updates::RetainedTop>,
    results: Results,
    progress: Option<(usize, usize)>,
    waiting: crate::motion::Waiting,
    job: Option<Job>,
    page: Option<Job>,
}
type Candidates = (Watch, HashSet<usize>);

fn narrower(previous: &str, query: &str) -> bool {
    !previous.is_empty()
        && query.len() > previous.len()
        && query.starts_with(previous)
        && history::verbatim_query(previous) == history::verbatim_query(query)
}

impl Scan {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_pending(stop: Arc<AtomicBool>) -> Self {
        Self {
            job: Some(Job {
                stop,
                _task: Task::ready(()),
            }),
            ..Self::default()
        }
    }

    pub(super) fn incomplete(&self) -> bool {
        self.busy() || self.page.is_some()
    }
    pub(super) fn settled(&self, history: &History, query: &str, scope: &filters::Scope) -> bool {
        if self.incomplete() || self.failed() || self.watch.as_ref().is_some_and(|w| !w.quiet()) {
            return false;
        }
        let query = query.trim().to_lowercase();
        if self.query.is_empty() {
            return query.is_empty() || history.records_in(Category::All, false, scope).is_empty();
        }
        self.query == query && self.metadata == *scope && self.revision == history.saved_revision
    }
    fn take_candidates(
        &mut self,
        query: &str,
        revision: u64,
        scope: (Category, bool),
    ) -> Option<Candidates> {
        if self.incomplete()
            || self.failed()
            || revision != self.revision
            || self.scope != Some(scope)
        {
            return None;
        }
        // A signalled watch crosses to the worker too, even on a plain
        // refresh. It forces verification instead of narrowing the result.
        if self.watch.as_ref()?.quiet() && !narrower(&self.query, query) {
            return None;
        }
        Some((self.watch.take()?, std::mem::take(&mut self.results.ids)))
    }

    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn show_progress(&mut self, empty: bool, cx: &mut Context<Panel>) -> bool {
        // Each scan owns its delay. A quick filter cannot flash the generic
        // message or inherit the previous timer. Real counts appear at once.
        let pending = empty && self.busy();
        let counted = self.progress.is_some();
        let show = self.waiting.visible(pending && !counted, cx);
        pending && (counted || show)
    }

    pub(super) fn waiting_label(&self) -> String {
        if let Some((checked, total)) = self.progress {
            tr_format!(
                "正在搜索 · 已检查 {checked}/{total}",
                "Searching · Checked {checked}/{total}",
                "搜尋中 · 已檢查 {checked}/{total}"
            )
        } else {
            tr("正在搜索…").into()
        }
    }
    pub(super) fn failed(&self) -> bool {
        self.results.failed
    }
    pub(super) fn matches(&self, id: usize) -> bool {
        self.results.ids.contains(&id)
    }
    pub(super) fn hit(&self, id: usize) -> Option<&Hit> {
        self.results.hits.get(&id)
    }
}

fn find(record: &Record, query: &str, verify: bool) -> Result<Option<Hit>, &'static str> {
    // Preview generation replaces control characters with spaces. Only use
    // it as a complete search key if that substitution cannot affect the hit.
    let preview = record.preview();
    if !verify
        && ((!query.contains(' ') && !query.contains(char::is_control) && !preview.contains('Σ'))
            || record.complete_preview())
    {
        let hit = Hit::find(&preview, query);
        if hit.is_some() || (record.kind() != Category::Files && record.count() <= 110) {
            return Ok(hit);
        }
    }
    match record.original()? {
        Content::Text(text) => Ok(Hit::find(&text, query)),
        Content::Files(paths) => Ok(paths.iter().find_map(|path| Hit::find(path, query))),
        _ => Err("无法读取原记录，历史已保留"),
    }
}

const DEBOUNCE_MS: u64 = 32;

impl Results {
    fn merge(&mut self, mut more: Self) {
        self.failed |= more.failed;
        self.ids.extend(more.ids);
        let available = grid::VIEW.saturating_sub(self.hits.len());
        self.hits.extend(more.hits.drain().take(available));
    }
}

struct Batch {
    results: Results,
    finished: bool,
}

enum Update {
    Matches(Batch, Option<Watch>),
    Checked(usize, usize),
}

// Report the number examined, never the number of matches. Updates are
// optional and use the same bounded channel as results. No polling timer.
#[derive(Default)]
struct Progress {
    last: Duration,
}

impl Progress {
    fn due(&mut self, elapsed: Duration) -> bool {
        if elapsed.saturating_sub(self.last) < Duration::from_millis(200) {
            return false;
        }
        self.last = elapsed;
        true
    }
}

// Read in display order. Yield after the first short slice, the first
// confirmed match, a page and a window. The remaining archive contributes
// IDs only. Only a single page window of short display snippets is retained.
struct Reader<'a> {
    records: std::vec::IntoIter<(usize, Record)>,
    query: &'a str,
    mask: SearchMask,
    verify: bool,
    stop: &'a AtomicBool,
    first: bool,
    found: usize,
}

impl<'a> Reader<'a> {
    // Only reuse candidates under the exact same directory, generation and
    // set of immutable originals. A changed witness invalidates previews and
    // both filters for this pass, even for an apparently non-matching row.
    fn start(
        mut records: Vec<(usize, Record)>,
        query: &'a str,
        stop: &'a AtomicBool,
        previous: Option<Candidates>,
    ) -> (Self, Option<Watch>) {
        let verify = previous.is_some();
        if let Some((watch, ids)) = previous
            && watch.accepts(&records)
        {
            records.retain(|(id, _)| ids.contains(id));
            return (Self::new(records, query, stop), Some(watch));
        }
        let watch = Watch::start(&records);
        let mut reader = Self::new(records, query, stop);
        reader.verify = verify;
        (reader, watch)
    }

    fn new(records: Vec<(usize, Record)>, query: &'a str, stop: &'a AtomicBool) -> Self {
        Self {
            records: records.into_iter(),
            query,
            mask: SearchMask::query(query),
            verify: false,
            stop,
            first: true,
            found: 0,
        }
    }

    fn next_batch(&mut self) -> Option<Batch> {
        self.read_batch(|_| {})
    }

    fn read_batch(&mut self, mut on_remaining: impl FnMut(usize)) -> Option<Batch> {
        let remaining = self.records.len();
        if remaining == 0 {
            return None;
        }
        let mut results = Results::default();
        let start = std::time::Instant::now();
        let goal = match self.found {
            0 if !self.first => 1,
            n if n < grid::PAGE => grid::PAGE,
            n if n < grid::VIEW => grid::VIEW,
            _ => usize::MAX,
        };
        for (index, (id, record)) in self.records.by_ref().enumerate() {
            if self.stop.load(Ordering::Acquire) {
                return None;
            }
            // An earlier reader may have reported a fault before the UI
            // moves the row into isolation. Do not serve its cached title.
            if record.failed() {
                results.failed = true;
            } else if self.verify || record.possible(&self.mask) {
                match find(&record, self.query, self.verify) {
                    Ok(Some(hit)) => {
                        results.ids.insert(id);
                        if self.found < grid::VIEW {
                            results.hits.insert(id, hit);
                        }
                        self.found += 1;
                    }
                    Ok(None) => {}
                    Err(_) => results.failed = true,
                }
            }
            if self.found >= goal
                || self.first
                    && (index + 1 >= grid::PAGE || start.elapsed() >= Duration::from_millis(8))
            {
                break;
            }
            if (index + 1).is_multiple_of(16) && index + 1 < remaining {
                on_remaining(remaining - index - 1);
            }
        }
        self.first = false;
        (!self.stop.load(Ordering::Acquire)).then_some(Batch {
            results,
            finished: self.records.len() == 0,
        })
    }
    fn complete(mut self) -> Results {
        let mut out = Results::default();
        while let Some(batch) = self.next_batch() {
            out.merge(batch.results);
        }
        out
    }
}

fn scan(records: Vec<(usize, Record)>, query: &str, stop: &AtomicBool) -> Results {
    Reader::new(records, query, stop).complete()
}

impl Panel {
    pub(super) fn search_progress(
        &mut self,
        current: &Arc<AtomicBool>,
        checked: usize,
        total: usize,
        cx: &mut Context<Self>,
    ) {
        // Once a result is visible the header already reports matches. Never
        // rebuild the grid, touch the selection or revive a superseded query.
        if self.parked
            || !self.rows.is_empty()
            || current.load(Ordering::Acquire)
            || !self
                .scan
                .job
                .as_ref()
                .is_some_and(|job| Arc::ptr_eq(&job.stop, current))
        {
            return;
        }
        self.scan.progress = Some((checked, total));
        cx.notify();
    }

    pub(super) fn search_saved(
        &mut self,
        change: Change,
        retained: Option<updates::RetainedTop>,
        cx: &mut Context<Self>,
    ) -> bool {
        let query = self.query.trim().to_lowercase();
        let progressive = matches!(change, Change::Filter | Change::Select(None));
        let same_metadata = self.scan.metadata == self.scope;
        // Only a completed, successful pass is reusable. An in-flight
        // category change must reprioritize the pending originals.
        if same_metadata
            && query == self.scan.query
            && self.scan.revision == self.history.saved_revision
            && !self.scan.busy()
            && !self.scan.results.failed
            && self.scan.watch.as_ref().is_none_or(Watch::quiet)
        {
            return false;
        }
        if self.scan.busy() && self.selected.is_none() {
            self.selected = self
                .scan
                .previous
                .filter(|id| self.history.get(*id).is_some());
        }
        let detail = self.detail_id().or(self.scan.detail).filter(|id| {
            Some(*id) == self.selected && matches!(change, Change::Filter | Change::Select(None))
        });
        let scope = (self.category, self.pinned_only);
        let previous = if same_metadata {
            self.scan
                .take_candidates(&query, self.history.saved_revision, scope)
        } else {
            None
        };
        self.scan = Scan::default();
        if self.status == "部分历史暂时无法搜索，记录已保留" {
            self.status = if self.recording.is_some() {
                "正在记录"
            } else {
                "记录已暂停"
            };
        }
        if detail.is_some() {
            self.preview = true;
        }
        if query.is_empty() {
            return false;
        }
        let records = self
            .history
            .records_in(self.category, self.pinned_only, &self.scope);
        if records.is_empty() {
            return false;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        self.scan.query = query.clone();
        self.scan.scope = Some(scope);
        self.scan.metadata = self.scope.clone();
        self.scan.revision = self.history.saved_revision;
        self.dismiss_preview(cx);
        self.scan.previous = self.selected.take();
        if let Change::Jump(id) = change {
            // Another filter can supersede an in-flight Ctrl+J. Do not
            // restore the unrelated selection that predated that jump.
            self.scan.previous = Some(id);
        }
        self.scan.detail = detail;
        self.scan.retained = retained;
        let intent = self.intent;
        self.wait_for_search();
        self.more = false;
        self.recent = None;
        self.counts.fill(0);
        let current = stop.clone();
        let task = cx.spawn(async move |panel, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(DEBOUNCE_MS))
                .await;
            if current.load(Ordering::Acquire) {
                return;
            }
            let (tx, rx) = async_channel::bounded(1);
            let _worker = cx.background_spawn(async move {
                let (mut reader, mut watch) = Reader::start(records, &query, &cancelled, previous);
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                // An empty previous result also needs a final notification.
                // Resident text, metadata and image OCR still use filter_view.
                if reader.records.len() == 0 {
                    let failed = watch.as_ref().is_some_and(|w| !w.unchanged());
                    let results = Results {
                        failed,
                        ..Results::default()
                    };
                    let _ = tx
                        .send(Update::Matches(
                            Batch {
                                results,
                                finished: true,
                            },
                            watch,
                        ))
                        .await;
                    return;
                }
                let total = reader.records.len();
                let started = std::time::Instant::now();
                let mut progress = Progress::default();
                while let Some(mut batch) = reader.read_batch(|remaining| {
                    if progress.due(started.elapsed()) {
                        let _ = tx.try_send(Update::Checked(total - remaining, total));
                    }
                }) {
                    let verified = if batch.finished {
                        let witness = watch.take();
                        batch.results.failed |= witness.as_ref().is_some_and(|w| !w.unchanged());
                        witness
                    } else {
                        None
                    };
                    if tx.send(Update::Matches(batch, verified)).await.is_err() {
                        return;
                    }
                }
            });
            let mut published = false;
            while let Ok(update) = rx.recv().await {
                if current.load(Ordering::Acquire) {
                    return;
                }
                let (batch, verified) = match update {
                    Update::Matches(batch, verified) => (batch, verified),
                    Update::Checked(checked, total) => {
                        if panel
                            .update(cx, |this, cx| {
                                this.search_progress(&current, checked, total, cx);
                            })
                            .is_err()
                        {
                            return;
                        }
                        continue;
                    }
                };
                let finished = batch.finished;
                if panel
                    .update(cx, |this, cx| {
                        // Hiding drops the job. An explicit history lookup may
                        // legitimately start before the panel is brought forward.
                        if current.load(Ordering::Acquire) {
                            return;
                        }
                        for id in batch.results.hits.keys() {
                            this.grid.invalidate_label(*id);
                        }
                        this.scan.results.merge(batch.results);
                        if !finished && !progressive {
                            return;
                        }
                        if finished {
                            this.scan.job.take();
                            this.scan.progress = None;
                            if !this.scan.failed() {
                                this.scan.watch = verified;
                            }
                        }
                        if this.intent != intent {
                            // A pointer/keyboard selection, copy or newer preview
                            // always wins over a late match for the previous ID.
                            this.scan.previous = None;
                            this.scan.detail = None;
                            this.scan.retained = None;
                            this.scan.move_after = None;
                        }
                        let restore = this.scan.previous.filter(|id| {
                            this.selected.is_none() && (finished || this.scan.matches(*id))
                        });
                        let first = !published || restore.is_some();
                        published = true;
                        let visible_change = if first { change } else { Change::Progress };
                        let retained = if first { this.scan.retained } else { None };
                        if let Some(id) = restore {
                            this.selected = Some(id);
                            if this.scan.detail == Some(id) {
                                this.preview = true;
                            }
                            this.scan.previous = None;
                            this.scan.detail = None;
                        }
                        if finished {
                            this.scan.previous = None;
                            this.scan.detail = None;
                            this.scan.retained = None;
                        }
                        if this.scan.failed() && this.intent == intent {
                            this.status = "部分历史暂时无法搜索，记录已保留";
                        }
                        let recent = this.recent;
                        this.show_results(visible_change, retained, cx);
                        if recent.is_some() {
                            this.recent = recent;
                        }
                        if !this.parked
                            && !this.rows.is_empty()
                            && this.search_ready(cx)
                            && let Some(step) = this.scan.move_after.take()
                        {
                            let focus = this.nav.handle(Stop::History).clone();
                            if this
                                .window
                                .update(cx, |_, w, _| w.is_window_active() && focus.is_focused(w))
                                .unwrap_or(false)
                            {
                                this.move_in_grid(step, false, cx);
                            }
                        }
                    })
                    .is_err()
                    || finished
                {
                    return;
                }
            }
        });
        self.scan.job = Some(Job { stop, _task: task });
        cx.notify();
        true
    }

    // Paging, pinning and switching categories can expose hits outside the
    // first page. Fetch just those fragments, never rescan all originals.
    pub(super) fn page_fragments(&mut self, cx: &mut Context<Self>) {
        self.scan.page.take();
        if self.scan.busy() || self.scan.results.ids.is_empty() {
            return;
        }
        self.scan
            .results
            .hits
            .retain(|id, _| self.rows.contains(id));
        let missing: Vec<_> = self
            .rows
            .iter()
            .filter_map(|&id| {
                if !self.scan.matches(id) || self.scan.hit(id).is_some() {
                    return None;
                }
                let Content::Saved(record) = &self.history.get(id)?.content else {
                    return None;
                };
                Some((id, record.clone()))
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let current = stop.clone();
        let query = self.scan.query.clone();
        let task = cx.spawn(async move |panel, cx| {
            let result = cx
                .background_spawn(async move { scan(missing, &query, &cancelled) })
                .await;
            let _ = panel.update(cx, |this, cx| {
                if current.load(Ordering::Acquire) {
                    return;
                }
                this.scan.page.take();
                for (id, hit) in result.hits {
                    if this.rows.contains(&id) {
                        this.grid.invalidate_label(id);
                        this.scan.results.hits.insert(id, hit);
                    }
                }
                if result.failed {
                    this.scan.watch = None;
                    this.scan.results.failed = true;
                    this.status = "部分原记录暂时无法读取，历史已保留";
                }
                cx.notify();
            });
        });
        self.scan.page = Some(Job { stop, _task: task });
    }
}

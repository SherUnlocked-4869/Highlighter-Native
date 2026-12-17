//! Search the immutable text/file originals on demand. One cancellable scan
//! holds at most one decrypted record and one page window of short fragments.
use super::*;
use grid::Hit;
use history::archive::Record;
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
    previous: Option<usize>,
    detail: Option<usize>,
    pub(super) retained: Option<updates::RetainedTop>,
    filtering: bool,
    results: Results,
    job: Option<Job>,
    page: Option<Job>,
}
impl Scan {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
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

fn find(record: &Record, query: &str) -> Result<Option<Hit>, &'static str> {
    // Preview generation replaces control characters with spaces. Only use
    // it as a complete search key if that substitution cannot affect the hit.
    let preview = record.preview();
    if !query.contains(' ') && !query.contains(char::is_control) && !preview.contains('Σ') {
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

fn scan(records: Vec<(usize, Record)>, query: &str, stop: &AtomicBool) -> Results {
    let mut out = Results::default();
    let letters = Record::letters(query);
    for (id, record) in records {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if !record.possible(letters) {
            continue;
        }
        match find(&record, query) {
            Ok(Some(hit)) => {
                out.ids.insert(id);
                if out.hits.len() < grid::VIEW {
                    out.hits.insert(id, hit);
                }
            }
            Ok(None) => {}
            Err(_) => out.failed = true,
        }
    }
    out
}

impl Panel {
    pub(super) fn search_saved(
        &mut self,
        change: Change,
        retained: Option<updates::RetainedTop>,
        cx: &mut Context<Self>,
    ) -> bool {
        let query = self.query.trim().to_lowercase();
        let filtering = matches!(change, Change::Filter);
        if query == self.scan.query && self.scan.revision == self.history.saved_revision {
            if !self.scan.busy() && !self.scan.results.failed {
                return false;
            }
            // The archive scan only uses the query. Category and pinned
            // filters are applied later by show_results, using live values.
            if self.scan.busy() && filtering && self.scan.filtering {
                self.scan.move_after = None;
                cx.notify();
                return true;
            }
        }
        if self.scan.busy() && self.selected.is_none() {
            self.selected = self
                .scan
                .previous
                .filter(|id| self.history.get(*id).is_some());
        }
        let detail = self
            .detail_id()
            .or(self.scan.detail)
            .filter(|id| {
                Some(*id) == self.selected && matches!(change, Change::Filter | Change::Select(None))
            });
        self.scan = Scan::default();
        if detail.is_some() {
            self.preview = true;
        }
        if query.is_empty() {
            return false;
        }
        let records = self.history.records();
        if records.is_empty() {
            return false;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        self.scan.query = query.clone();
        self.scan.revision = self.history.saved_revision;
        self.scan.previous = self.selected.take();
        if let Change::Jump(id) = change {
            // Another filter can supersede an in-flight Ctrl+J. Do not
            // restore the unrelated selection that predated that jump.
            self.scan.previous = Some(id);
        }
        self.scan.detail = detail;
        self.scan.retained = retained;
        self.scan.filtering = filtering;
        self.preview = false;
        self.sync_preview(cx);
        self.wait_for_search();
        self.more = false;
        self.recent = None;
        self.counts.fill(0);
        let current = stop.clone();
        let task = cx.spawn(async move |panel, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let results = cx
                .background_spawn(async move { scan(records, &query, &cancelled) })
                .await;
            let _ = panel.update(cx, |this, cx| {
                if current.load(Ordering::Acquire) {
                    return;
                }
                this.scan.job.take();
                this.selected = this.scan.previous.take();
                // Only the stable ID survives a filter change. A detail
                // which is no longer a hit must not reappear or be copied.
                if this
                    .scan
                    .detail
                    .take()
                    .is_some_and(|id| Some(id) == this.selected)
                {
                    this.preview = true;
                }
                if results.failed {
                    this.status = "部分历史暂时无法搜索，记录已保留";
                }
                this.scan.results = results;
                let recent = this.recent;
                let retained = this.scan.retained.take();
                this.show_results(change, retained, cx);
                if recent.is_some() {
                    this.recent = recent;
                }
                if let Some(step) = this.scan.move_after.take()
                    && !this.parked
                    && !this.rows.is_empty()
                    && this.search_ready(cx)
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
            });
        });
        self.scan.job = Some(Job { stop, _task: task });
        cx.notify();
        true
    }

    // Paging, pinning and switching categories can expose hits outside the
    // first page. Fetch just those fragments, never rescan all originals.
    pub(super) fn page_fragments(&mut self, cx: &mut Context<Self>) {
        self.scan.page.take();
        if self.scan.results.ids.is_empty() {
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
                    this.status = "部分原记录暂时无法读取，历史已保留";
                }
                cx.notify();
            });
        });
        self.scan.page = Some(Job { stop, _task: task });
    }
}

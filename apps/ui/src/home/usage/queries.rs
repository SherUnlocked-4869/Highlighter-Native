//! Only the currently visible page can publish an answer. A burst of changes
//! costs at most one running read and one pending read, including hour drilldown.
use super::*;
mod recent;
#[cfg(all(test, todo_view_tests))]
mod fixture;

#[derive(Default)]
pub(super) struct Queue {
    cache: recent::Cache,
    epoch: u64,
    running: bool,
    generation: u64,
    pending: Option<Box<Request>>,
}

enum Finish {
    Apply,
    Start(u64, Box<Request>),
    Discard,
}

struct Request {
    store: husage::Store,
    view: View,
}

enum View {
    Disabled,
    Dashboard {
        spec: QuerySpec,
        yearly: bool,
        day: Option<String>,
    },
    Hour {
        spec: QuerySpec,
        day: String,
        owner: u64,
    },
}

impl Queue {
    fn request(&mut self, request: Request) -> Option<(u64, Request)> {
        self.generation = self.generation.wrapping_add(1);
        if self.running {
            // Allocate at most one pending slot per burst of filter changes.
            if let Some(pending) = self.pending.as_deref_mut() {
                *pending = request;
            } else {
                self.pending = Some(Box::new(request));
            }
            None
        } else {
            self.running = true;
            Some((self.generation, request))
        }
    }

    pub(super) fn invalidate_cache(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.cache = recent::Cache::default();
    }

    fn invalidate(&mut self) {
        self.invalidate_cache();
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
    }

    fn finish(&mut self, generation: u64) -> Finish {
        if let Some(next) = self.pending.take() {
            return Finish::Start(self.generation, next);
        }
        self.running = false;
        if self.generation == generation {
            Finish::Apply
        } else {
            Finish::Discard
        }
    }
}

#[derive(Debug)]
struct Dashboard {
    last_scan_at: Option<i64>,
    db_size_bytes: u64,
    prices: Vec<husage::PriceVersion>,
    snapshots: Result<Vec<husage::exchange::SnapshotMeta>, String>,
    sources: Vec<SourceStatus>,
    summary: SummaryPayload,
    daily: DailyPayload,
    breakdown: BreakdownPayload,
    heatmap: Option<HeatmapPayload>,
    hours: Option<HourlyPayload>,
    models: Vec<String>,
    projects: Vec<DetailProject>,
}

#[derive(Debug)]
enum Answer {
    Disabled(u64),
    Page(Box<Dashboard>),
    Hour {
        owner: u64,
        day: String,
        hours: Option<HourlyPayload>,
    },
}

impl Request {
    fn query(
        &self,
        data: &husage::UsageData,
        db_size: u64,
        snapshots: Result<Vec<husage::exchange::SnapshotMeta>, String>,
    ) -> Result<Answer, String> {
        match &self.view {
            View::Dashboard { spec, yearly, day } => {
                let result = Dashboard::build(data, spec, *yearly, day.clone(), db_size, snapshots)
                    .map_err(|_| platform_win::locale::usage_text(RANGE_INVALID).to_owned())?;
                Ok(Answer::Page(Box::new(result)))
            }
            View::Hour { spec, day, owner } => {
                let hours = query::hourly(data, spec, day).ok();
                Ok(Answer::Hour {
                    owner: *owner,
                    day: day.clone(),
                    hours,
                })
            }
            View::Disabled => unreachable!(),
        }
    }
}

impl Dashboard {
    fn build(
        data: &husage::UsageData,
        spec: &QuerySpec,
        yearly: bool,
        day: Option<String>,
        db_size_bytes: u64,
        snapshots: Result<Vec<husage::exchange::SnapshotMeta>, String>,
    ) -> Result<Self, RangeError> {
        let summary = query::summary(data, spec)?;
        let daily = query::daily(data, spec)?;
        let mut scope = spec.clone();
        scope.model = None;
        let breakdown = query::breakdown(data, &scope)?;
        let mut models: Vec<_> = breakdown
            .models
            .iter()
            .filter_map(|m| {
                let name = m.model.trim();
                (!name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control))
                    .then(|| name.to_owned())
            })
            .collect();
        models.sort_unstable();
        models.dedup();
        if let Some(current) = &spec.model
            && !models.contains(current)
        {
            models.insert(0, current.clone());
        }
        let projects = summary
            .details
            .as_ref()
            .map(|d| d.projects.clone())
            .unwrap_or_default();
        let hours = day
            .map(|day| query::hourly(data, spec, &day.clamp(daily.from.clone(), daily.to.clone())))
            .transpose()?;
        Ok(Self {
            last_scan_at: data.last_scan_at,
            db_size_bytes,
            prices: data.prices.clone(),
            snapshots,
            sources: UsageSource::ALL
                .iter()
                .map(|&source| {
                    data.sources
                        .get(&source)
                        .cloned()
                        .unwrap_or_else(|| SourceStatus::new(SourceState::Absent))
                })
                .collect(),
            summary,
            daily,
            breakdown,
            models,
            projects,
            hours,
            heatmap: yearly.then(|| query::heatmap(data, spec, 52)).transpose()?,
        })
    }
}

impl Usage {
    fn clear_chart_pointer(&mut self) {
        self.trend_hover = None;
        self.trend_cursor = None;
        self.guide.set(None);
        self.heat_hover = None;
    }

    pub(super) fn reload_queries(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.jobs.active() == Some(jobs::Operation::Clear) {
            return;
        }
        self.clear_chart_pointer();
        self.hourly_generation = self.hourly_generation.wrapping_add(1);
        if self.load_error.take().is_some() {
            self.loaded = false;
        }
        let view = if self.enabled {
            let spec = self.make_spec().unwrap_or_else(|_| {
                // A date may have become invalid after a system time change.
                // Keep the editor and error visible if the report falls back.
                self.custom_editing = true;
                self.custom_error = Some((RANGE_INVALID, self.custom_to.entity_id()));
                let target = self.pending_filter.as_mut().unwrap_or(&mut self.filter);
                target.period = Period::Last7;
                target.custom_range = None;
                self.make_spec()
                    .unwrap_or_else(|_| QuerySpec::all(Self::tz(), Self::now()))
            });
            let day = self
                .modal
                .as_ref()
                .filter(|d| d.granularity == ModalGranularity::Hour)
                .map(|d| d.day.clone());
            View::Dashboard {
                spec,
                yearly: self.heat_view == HeatView::Yearly,
                day,
            }
        } else {
            View::Disabled
        };
        self.enqueue(view, cx);
    }

    pub(super) fn request_hours(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = &self.modal else { return };
        if !self.visible
            || self.queries.running
            || detail.granularity != ModalGranularity::Hour
            || detail.hours.as_ref().is_some_and(|h| h.day == detail.day)
        {
            return;
        }
        let (Ok(mut spec), Some(days)) = (self.make_spec(), self.daily.as_ref()) else {
            return;
        };
        // Keep the range of the displayed snapshot even across midnight.
        spec.period = Period::Custom;
        spec.from = Some(days.from.clone());
        spec.to = Some(days.to.clone());
        self.enqueue(
            View::Hour {
                spec,
                day: detail.day.clone(),
                owner: self.hourly_generation,
            },
            cx,
        );
    }

    pub(super) fn querying(&self) -> bool {
        self.queries.running
    }

    fn enqueue(&mut self, view: View, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            self.receive(Err(husage::StoreError::Io.message().to_owned()), cx);
            return;
        };
        if let Some((generation, request)) = self.queries.request(Request { store, view }) {
            self.start_query(generation, request, cx);
        }
        cx.notify();
    }

    fn start_query(&mut self, generation: u64, request: Request, cx: &mut Context<Self>) {
        let epoch = self.queries.epoch;
        let mut cache = std::mem::take(&mut self.queries.cache);
        let task = cx.background_spawn(async move {
            let answer = cache.read(&request);
            (answer, cache)
        });
        cx.spawn(async move |this, cx| {
            let (answer, cache) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.queries.epoch == epoch && this.visible && this.enabled {
                    this.queries.cache = cache;
                }
                match this.queries.finish(generation) {
                    Finish::Start(generation, next) => this.start_query(generation, *next, cx),
                    Finish::Apply if this.visible => this.receive(answer, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn commit_filter(&mut self) {
        if let Some(next) = self.pending_filter.take() {
            // The user can still hover over the old chart during a slow read.
            // Its column indices need not identify the same dates on the new one.
            self.clear_chart_pointer();
            self.filter = next;
        }
    }

    fn receive(&mut self, answer: Result<Answer, String>, cx: &mut Context<Self>) {
        match answer {
            Err(message) => {
                // Retry the requested scope, but never pair it with stale data.
                self.forget_page();
                self.load_error = Some(message);
            }
            Ok(Answer::Disabled(size)) => self.db_size_bytes = size,
            Ok(Answer::Page(page)) => {
                // Only Queue::finish's latest generation reaches receive().
                // Publish the controls and all report sections in one update.
                self.commit_filter();
                self.apply_page(*page);
                // The selected modal date may have changed during the read.
                self.request_hours(cx);
            }
            Ok(Answer::Hour { owner, day, hours }) => {
                if owner == self.hourly_generation
                    && let Some(detail) = &mut self.modal
                    && detail.granularity == ModalGranularity::Hour
                    && detail.day == day
                {
                    detail.hours = hours;
                } else {
                    self.request_hours(cx);
                }
            }
        }
        self.loaded = true;
        cx.notify();
    }

    fn apply_page(&mut self, page: Dashboard) {
        self.last_scan_at = page.last_scan_at;
        self.db_size_bytes = page.db_size_bytes;
        self.prices = page.prices;
        if self.price_removal.as_ref().is_some_and(|row| !self.prices.contains(row)) {
            self.price_removal = None;
        }
        if let Some(origin) = &self.price_origin {
            self.price_editing = Some(
                self.prices
                    .iter()
                    .position(|row| {
                        row.model == origin.model && row.effective_from == origin.effective_from
                    })
                    .unwrap_or(usize::MAX),
            );
        }
        self.snapshot_error = page.snapshots.as_ref().err().cloned();
        self.snapshots = page.snapshots.unwrap_or_default();
        self.sources = page.sources;
        self.models = page.models;
        self.projects = page.projects;
        self.summary = Some(page.summary);
        self.breakdown_scope = Some(page.breakdown);
        if self.heatmap.is_none()
            && let Some(heat) = &page.heatmap
        {
            self.heat_scroll
                .scroll_to_item(heat.weeks.len().saturating_sub(1));
        }
        self.heatmap = page.heatmap;
        if let Some(detail) = &mut self.modal {
            detail.day = detail
                .day
                .clone()
                .clamp(page.daily.from.clone(), page.daily.to.clone());
            detail.page = detail
                .page
                .min(page.daily.rows.len().saturating_sub(1) / TREND_PAGE_DAYS);
            detail.hours = page.hours.filter(|h| h.day == detail.day);
        }
        self.daily = Some(page.daily);
    }

    pub(super) fn forget_page(&mut self) {
        self.queries.invalidate();
        // Preserve the requested range for a later visit, but discard all data.
        self.commit_filter();
        self.loaded = false;
        self.load_error = None;
        self.sources = Vec::new();
        self.summary = None;
        self.daily = None;
        self.breakdown_scope = None;
        self.heatmap = None;
        self.models = Vec::new();
        self.projects = Vec::new();
        self.prices = Vec::new();
        self.snapshots = Vec::new();
        self.snapshot_error = None;
        self.last_scan_at = None;
        self.db_size_bytes = 0;
        self.dismiss_detail();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod projections;
    use std::fs;

    fn request(index: usize) -> Request {
        Request {
            store: husage::Store::at(index.to_string().into()),
            view: View::Disabled,
        }
    }

    #[test]
    fn twenty_filters_keep_one_running_and_only_publish_the_last_answer() {
        let mut q = Queue::default();
        let (first, _) = q.request(request(0)).unwrap();
        let mut slot = None;
        for i in 1..=20 {
            assert!(q.request(request(i)).is_none());
            let current = std::ptr::from_ref(q.pending.as_deref().unwrap());
            assert_eq!(*slot.get_or_insert(current), current);
        }
        // Applies to a stale success and a stale failure alike.
        let Finish::Start(last, req) = q.finish(first) else {
            panic!("old result became visible")
        };
        assert_eq!(req.store.dir().to_str(), Some("20"));
        assert!(q.running);
        assert!(matches!(q.finish(last), Finish::Apply));
        assert!(!q.running);
    }

    #[test]
    fn leaving_drops_pending_and_reopening_does_not_start_a_second_reader() {
        let mut q = Queue::default();
        let (first, _) = q.request(request(1)).unwrap();
        assert!(q.request(request(2)).is_none());
        q.invalidate();
        assert!(q.pending.is_none());
        assert!(q.request(request(3)).is_none());
        let Finish::Start(again, req) = q.finish(first) else {
            panic!("reopen lost")
        };
        assert_eq!(req.store.dir().to_str(), Some("3"));
        q.invalidate();
        assert!(matches!(q.finish(again), Finish::Discard));
        assert!(!q.running);
    }

    pub(super) struct TestStore(pub(super) husage::Store);
    impl TestStore {
        pub(super) fn new() -> Self {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("highlighter-page-{}-{seed}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(husage::Store::at(dir))
        }
        fn read(&self, view: View) -> Result<Answer, String> {
            recent::Cache::default().read(&Request {
                store: self.0.clone(),
                view,
            })
        }
    }
    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.dir());
        }
    }

    fn page() -> View {
        let now = husage::time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap();
        let mut spec = QuerySpec::all(TimeZone::Utc, now);
        spec.model = Some("demo".into());
        View::Dashboard {
            spec,
            yearly: true,
            day: Some("2026-12-02".into()),
        }
    }

    #[test]
    fn disabled_only_measures_files_while_enabled_handles_corruption_and_backup() {
        let store = TestStore::new();
        let main = store.0.dir().join("usage.json");
        fs::write(&main, b"broken").unwrap();
        assert!(matches!(
            store.read(View::Disabled),
            Ok(Answer::Disabled(6))
        ));
        assert!(store.read(page()).is_err());
        fs::remove_file(&main).unwrap();
        let mut data = husage::UsageData::default();
        for (i, model) in ["demo", "alt"].into_iter().enumerate() {
            data.buckets.push(husage::Bucket {
                source: UsageSource::ALL[0],
                model: model.into(),
                hour_start: husage::time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap(),
                totals: Totals {
                    total_tokens: 12 + i as u64,
                    billable_total_tokens: 12 + i as u64,
                    ..Default::default()
                },
                usage_precision: None,
            });
        }
        store.0.save(&data).unwrap();
        fs::rename(&main, store.0.dir().join("usage.json.bak")).unwrap();
        fs::write(&main, b"broken").unwrap();
        let Answer::Page(p) = store.read(page()).unwrap() else {
            panic!("missing page")
        };
        assert_eq!(p.summary.totals.totals.total_tokens, 12);
        assert_eq!(p.models, ["alt", "demo"]);
        assert_eq!(p.hours.unwrap().day, p.daily.to);
        assert_eq!(p.heatmap.unwrap().weeks.len(), 52);
    }
}

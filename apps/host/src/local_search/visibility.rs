//! The search window lives in its own process. Invalidate its pending IPC
//! immediately on a visibility transition, without waiting for IPC or cache
//! locks on GPUI's thread. Keep the merged UI list separate from this cache.
use super::{Instant, QueryResult, QuerySpec, ResultCache, SearchError, SearchItem, query_cache};
use std::sync::atomic::{AtomicU64, Ordering};

const HIDDEN_LIMIT: usize = 2 * 1024 * 1024;
static VISIBILITY: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CacheGeneration(u64);

impl CacheGeneration {
    pub fn current() -> Self {
        Self(VISIBILITY.load(Ordering::Acquire))
    }

    /// Called synchronously by the panel on both hide and reactivate. A
    /// delayed hide worker must never remove newly fetched visible results.
    pub fn changed() -> Self {
        Self(VISIBILITY.fetch_add(1, Ordering::AcqRel).wrapping_add(1))
    }

    pub(super) fn check(self) -> Result<(), SearchError> {
        if self == Self::current() {
            Ok(())
        } else {
            Err(SearchError::new("cancelled", "已取消查询"))
        }
    }

    /// Run only on a background executor. Drop possibly thousands of strings
    /// after releasing the shared mutex. No notification or polling needed.
    pub fn trim_hidden(self, current: &[QuerySpec]) {
        let discarded = {
            let mut cache = query_cache().lock().unwrap_or_else(|e| e.into_inner());
            cache.trim(self, Self::current(), current, Instant::now())
        };
        drop(discarded);
    }
}

fn capacity(result: &QueryResult) -> usize {
    let rows = result.items.capacity() * size_of::<SearchItem>();
    rows + result
        .items
        .iter()
        .map(|i| {
            i.name.capacity()
                + i.path.capacity()
                + i.extension.capacity()
                + i.full_path.capacity()
                + i.highlighted_name.capacity()
                + i.highlighted_path.capacity()
        })
        .sum::<usize>()
}

impl ResultCache {
    fn trim(
        &mut self,
        hide: CacheGeneration,
        current: CacheGeneration,
        keep: &[QuerySpec],
        now: Instant,
    ) -> Self {
        let mut discarded = Self::default();
        if hide != current {
            return discarded;
        }
        let mut remaining = HIDDEN_LIMIT;
        let mut old = std::mem::take(&mut self.0);
        while let Some(entry) = old.pop_back() {
            // Only examine row capacities in matching batches (at most two).
            let take = now < entry.2
                && keep.contains(&entry.0)
                && reserve_bytes(&mut remaining, capacity(&entry.1));
            if take {
                self.0.push_front(entry);
            } else {
                discarded.0.push_back(entry);
            }
        }
        discarded
    }

    pub(super) fn insert_live(
        &mut self,
        spec: QuerySpec,
        result: &QueryResult,
        now: Instant,
        current: impl Fn() -> bool,
    ) {
        if !current() {
            return;
        }
        let copy = result.clone();
        if !current() {
            return;
        }
        self.insert(spec, copy, now);
        // Hiding does not take the cache lock. If it raced this insertion,
        // withdraw precisely the new item while we still have the lock.
        if !current() {
            self.0.pop_back();
        }
    }
}

fn reserve_bytes(remaining: &mut usize, bytes: usize) -> bool {
    let Some(left) = remaining.checked_sub(bytes) else {
        return false;
    };
    *remaining = left;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_search::{CachePolicy, plan_search};
    use std::time::Duration;

    const HIDE: CacheGeneration = CacheGeneration(1);

    fn specs(term: &str, n: u32) -> Vec<QuerySpec> {
        plan_search(term, "", true, n, "name-asc")
    }
    fn rows(n: usize, width: usize) -> QueryResult {
        let row = SearchItem {
            name: "示例.txt".into(),
            path: "p".repeat(width),
            extension: "txt".into(),
            size: 12,
            modified_at: 1,
            full_path: format!("{}\\示例.txt", "p".repeat(width)),
            is_folder: false,
            highlighted_name: "示例".into(),
            highlighted_path: "folder".into(),
        };
        QueryResult {
            total: n as u32,
            items: vec![row; n],
        }
    }
    fn bytes(cache: &ResultCache) -> usize {
        cache.0.iter().map(|entry| capacity(&entry.1)).sum()
    }

    #[test]
    fn hidden_cache_keeps_exact_conditions_until_each_original_expiry() {
        let now = Instant::now();
        let keys = specs("合同", 600);
        for (age, expected) in [(490, 2), (510, 1), (1990, 1), (2010, 0)] {
            let mut cache = ResultCache::default();
            cache.insert(keys[0].clone(), QueryResult::default(), now);
            cache.insert(keys[1].clone(), rows(6, 40), now);
            for mut spec in specs("合同", 600) {
                spec.sort_mode = "path-desc".into();
                cache.insert(spec, rows(3, 12), now);
            }
            let at = now + Duration::from_millis(age);
            cache.trim(HIDE, HIDE, &keys, at);
            assert_eq!(cache.0.len(), expected);
            let hits = keys
                .iter()
                .filter(|key| cache.lookup(key, CachePolicy::Recent, at).is_some())
                .count();
            assert_eq!(hits, expected);
            assert!(cache.lookup(&keys[1], CachePolicy::Refresh, at).is_none());
            assert!(cache.lookup(&keys[1], CachePolicy::Recent, at).is_none());
        }
    }

    #[test]
    fn late_ipc_and_old_trim_never_displace_the_reopened_query() {
        let mut cache = ResultCache::default();
        let now = Instant::now();
        let fresh = specs("新", 2000)[0].clone();
        cache.insert(fresh.clone(), rows(1, 4), now);
        let stale = specs("旧", 2000)[0].clone();
        for race in 0..=2 {
            let calls = std::cell::Cell::new(0);
            cache.insert_live(stale.clone(), &rows(1, 4), now, || {
                let n = calls.get();
                calls.set(n + 1);
                n < race
            });
            assert_eq!(cache.0.len(), 1);
            assert_eq!(cache.0.front().unwrap().0, fresh);
        }
        cache.trim(HIDE, CacheGeneration(2), &[], now);
        assert_eq!(cache.0.len(), 1);
        cache.trim(HIDE, HIDE, &[], now);
        assert_eq!(bytes(&cache), 0);
    }

    #[test]
    fn hidden_cache_pressure_and_release() {
        let now = Instant::now();
        for (n, batches, width, expected) in [
            (600, 2, 96, 2),
            (600, 8, 96, 2),
            (2000, 24, 96, 2),
            (2000, 24, 240, 1),
        ] {
            let mut cache = ResultCache::default();
            let mut keep = Vec::new();
            for i in 0..batches / 2 {
                keep = specs(&i.to_string(), n);
                for key in &keep {
                    cache.insert(key.clone(), rows(n as usize, width), now);
                }
            }
            let before = bytes(&cache);
            let start = Instant::now();
            let removed = cache.trim(HIDE, HIDE, &keep, now);
            let trim = start.elapsed();
            let start = Instant::now();
            drop(removed);
            let release = start.elapsed();
            let after = bytes(&cache);
            eprintln!(
                "rows={n} batches={batches} width={width} before={before} after={after} trim={trim:?} release={release:?}"
            );
            assert_eq!(cache.0.len(), expected);
            assert!(after <= HIDDEN_LIMIT);
            if batches > 2 {
                assert!(after < before);
            }
            assert_eq!(cache.0.back().unwrap().0, keep[1]);
            cache.trim(HIDE, HIDE, &keep, now + Duration::from_secs(3));
            assert_eq!(bytes(&cache), 0);
        }
    }
}

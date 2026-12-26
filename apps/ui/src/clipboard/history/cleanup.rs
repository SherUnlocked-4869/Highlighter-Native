//! A review covers the entire filtered view, not just the current page or
//! the cross-category candidates used while searching. Keep identities only.
use super::*;
use crate::clipboard::filters::Scope;
use std::sync::{Weak, atomic::AtomicBool};

struct Entry {
    id: usize,
    timestamp: u64,
    source: Option<Arc<str>>,
    digest: Option<[u8; 32]>,
    preview: Weak<str>,
    ocr: Option<Weak<str>>,
    original: Option<Content>,
}

impl Entry {
    fn of(item: &Item) -> Self {
        Self {
            id: item.id,
            timestamp: item.recorded,
            source: item.source.clone(),
            digest: item.digest,
            preview: Arc::downgrade(&item.preview),
            ocr: item.ocr.as_ref().map(Arc::downgrade),
            // Archived content clones only a reference to its immutable
            // backing. Do not copy resident text or retain preview pixels.
            original: match &item.content {
                Content::Saved(_) | Content::Archived(_) => Some(item.content.clone()),
                _ => None,
            },
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.id == other.id
            && self.timestamp == other.timestamp
            && self.source == other.source
            && self.digest == other.digest
            && self.preview.ptr_eq(&other.preview)
            && self.original == other.original
            && match (&self.ocr, &other.ocr) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(in crate::clipboard) struct Plan {
    archive: Weak<AtomicUsize>,
    scope: Scope,
    revision: u64,
    last_id: usize,
    total: usize,
    rows: Vec<Entry>,
}

impl Plan {
    pub(in crate::clipboard) fn counts(&self) -> (usize, usize, usize) {
        (self.total, self.rows.len(), self.total - self.rows.len())
    }

    pub(in crate::clipboard) fn persistent(&self) -> bool {
        self.rows.iter().any(|row| row.timestamp != 0)
    }

    // On a worker, validate even records that matched a summary. Drop
    // each decrypted original before moving on to the next. The same
    // checks as copy/OCR bind IDs, content fingerprints and image size.
    pub(in crate::clipboard) fn readable(&self, stop: &AtomicBool) -> bool {
        !self.rows.is_empty()
            && self.rows.iter().all(|row| {
                !stop.load(Ordering::Acquire)
                    && match &row.original {
                        Some(Content::Saved(r)) => !r.pending() && r.original().is_ok(),
                        Some(Content::Archived(p)) => !p.pending() && p.original().is_ok(),
                        _ => row.timestamp == 0,
                    }
            })
    }
}

impl History {
    pub(in crate::clipboard) fn source_cleanup_blocked(&self, scope: &Scope) -> bool {
        scope.by_source() && self.sources_unavailable()
    }

    pub(in crate::clipboard) fn removal_plan(
        &self,
        scope: &Scope,
        query: &str,
        category: Category,
        pinned_only: bool,
        saved_match: impl Fn(usize) -> bool,
    ) -> Plan {
        let (ids, _) = self.filter_in(scope, query, category, pinned_only, saved_match);
        let total = ids.len();
        // filter_in preserves History order. Merge the two ordered sequences
        // in one pass even when all five thousand originals match.
        let mut ids = ids.into_iter().peekable();
        let mut rows = Vec::new();
        for item in &self.items {
            if ids.peek() != Some(&item.id) {
                continue;
            }
            ids.next();
            if !item.pinned {
                rows.push(Entry::of(item));
            }
        }
        Plan {
            archive: Arc::downgrade(&self.disk),
            scope: scope.clone(),
            revision: self.saved_revision,
            last_id: self.next,
            total,
            rows,
        }
    }

    pub(in crate::clipboard) fn remove_reviewed(
        &mut self,
        plan: &Plan,
        scope: &Scope,
        query: &str,
        category: Category,
        pinned_only: bool,
        saved_match: impl Fn(usize) -> bool,
    ) -> bool {
        let current = self.removal_plan(scope, query, category, pinned_only, saved_match);
        if plan.rows.is_empty()
            || plan.scope != *scope
            || self.source_cleanup_blocked(scope)
            || !plan.archive.ptr_eq(&current.archive)
            || plan.revision != self.saved_revision
            || plan.last_id != self.next
            || plan.counts() != current.counts()
            || !plan.rows.iter().zip(&current.rows).all(|(a, b)| a.same(b))
            || self.anomalies() != 0
            || self
                .notify
                .as_ref()
                .is_some_and(archive::Notify::fault_pending)
        {
            return false;
        }
        let mut rows = plan.rows.iter().peekable();
        self.items.retain_mut(|item| {
            if rows.peek().is_none_or(|entry| entry.id != item.id) {
                return true;
            }
            rows.next();
            if item.thumbnail.is_some() {
                self.pixels -= item.cost;
                if let Some(image) = item.thumbnail.release() {
                    self.retired.push(image);
                }
            } else {
                self.bytes -= item.cost;
            }
            false
        });
        self.saved_revision = self.saved_revision.wrapping_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(h: &History) -> Plan {
        h.removal_plan(&Scope::default(), "match", Category::All, false, |_| false)
    }
    fn remove(h: &mut History, plan: &Plan) -> bool {
        h.remove_reviewed(
            plan,
            &Scope::default(),
            "match",
            Category::All,
            false,
            |_| false,
        )
    }

    #[test]
    fn recheck_rejects_insertions_reused_ids_new_backings_and_pin_changes() {
        let mut h = History::default();
        let id = h.add("match".into()).unwrap();
        let before = plan(&h);
        assert_eq!(before.counts(), (1, 1, 0));
        let mut other = History::default();
        assert_eq!(id, other.add("match".into()).unwrap());
        assert!(!remove(&mut other, &before));
        h.pin(id);
        assert!(!remove(&mut h, &before));
        h.pin(id);
        let before = plan(&h);
        let extra = h.add("different".into()).unwrap();
        assert!(!remove(&mut h, &before));
        h.remove(extra);
        assert!(!remove(&mut h, &before));
        let before = plan(&h);
        h.recorded(id, Some("new.exe".into()), false);
        assert!(!remove(&mut h, &before));
        let before = plan(&h);
        let mut replacement = Item::new(Content::Text("match".into())).unwrap();
        replacement.id = id;
        replacement.source = h.items[0].source.clone();
        h.items[0] = replacement;
        assert!(!remove(&mut h, &before));
        assert_eq!(h.len(), 1);
        let before = plan(&h);
        assert!(!before.persistent());
        assert!(!before.readable(&AtomicBool::new(true)));
        assert!(before.readable(&AtomicBool::new(false)));
        assert!(remove(&mut h, &before));
        assert_eq!((h.len(), h.bytes), (0, 0));
        assert!(!remove(&mut h, &before));
    }

    #[test]
    fn ocr_changes_cancel_an_old_review_and_success_releases_the_pixel_budget() {
        let mut h = History::default();
        let image = Bitmap::from_session_pixels(1, 1, vec![0; 4]).unwrap();
        let id = h.insert(Item::new(Content::Image(image)).unwrap()).unwrap();
        assert!(h.remember_ocr(id, "match".into()));
        let before = plan(&h);
        h.replace_ocr(id, [2, 3], Some("match updated".into()));
        assert!(!remove(&mut h, &before));
        assert!(h.pixels > 0);
        let next = plan(&h);
        assert!(remove(&mut h, &next));
        assert_eq!(h.pixels, 0);
    }
}

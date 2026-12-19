//! The background readers can outlive a deleted or repaired row. Each fault
//! belongs to one particular backing, never just an ID that may be live again.
use super::*;

#[derive(Clone)]
pub(super) struct Fault {
    failed: Arc<AtomicBool>,
    notify: Notify,
}
impl Fault {
    pub(super) fn new(notify: &Notify) -> Self {
        Self {
            failed: Arc::default(),
            notify: notify.clone(),
        }
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    pub(super) fn report(&self) {
        if !self.failed.swap(true, Ordering::AcqRel) {
            self.notify.pending.store(true, Ordering::Release);
            let _ = self.notify.wake.try_send(());
        }
    }
}

impl Meta {
    pub(super) fn size(&self, root: &Path) -> usize {
        fs::metadata(self.path(root)).map_or(0, |m| m.len().min(u32::MAX as u64) as usize)
    }

    // Validate a single original. Shed each decoded payload before continuing
    // to the next ID, even if a retry covers many previously offline images.
    fn repair(&self, root: &Path, notify: &Notify) -> Option<Item> {
        let (mut item, _) = self.load(root).ok()?;
        let path = self.path(root);
        if let Content::Image(image) = &item.content {
            let photo = Photo::stored(self.id, image, path, notify)?;
            item = self.item(Content::Archived(photo)).ok()?;
        } else {
            Record::offload(&mut item, Some(path), notify)?;
        }
        Some(item)
    }
}

impl Writer {
    pub(in crate::clipboard) fn repair(
        &self,
        h: &History,
    ) -> impl FnOnce() -> Vec<Item> + Send + 'static {
        let held = h.isolated.clone();
        let root = self.root.clone();
        let notify = h.notify.clone().expect("archive observer");
        move || {
            held.into_iter()
                .filter_map(|meta| meta.repair(&root, &notify))
                .collect()
        }
    }
}

impl History {
    pub(in crate::clipboard) fn anomalies(&self) -> usize {
        self.isolated.len()
    }

    // A new collection may race with the UI observer. Move a failed record
    // out of the eviction set before enforcing limits or clearing history.
    pub(in crate::clipboard) fn collect_failures(&mut self) -> bool {
        if !self
            .notify
            .as_ref()
            .is_some_and(|signal| signal.pending.swap(false, Ordering::AcqRel))
        {
            return false;
        }
        let before = self.items.len();
        self.items.retain_mut(|item| {
            let failed = match &item.content {
                Content::Saved(record) => record.failed(),
                Content::Archived(photo) => photo.fault.failed(),
                _ => false,
            };
            if !failed {
                return true;
            }
            self.isolated.push(Meta::of(item));
            if item.thumbnail.is_some() {
                self.pixels -= item.cost;
                if let Some(thumb) = item.thumbnail.release() {
                    self.retired.push(thumb);
                }
            } else {
                self.bytes -= item.cost;
            }
            false
        });
        if before == self.items.len() {
            return false;
        }
        self.saved_revision = self.saved_revision.wrapping_add(1);
        true
    }

    pub(in crate::clipboard) fn restore(&mut self, repaired: Vec<Item>) -> usize {
        let mut valid: HashMap<_, _> = repaired.into_iter().map(|item| (item.id, item)).collect();
        let mut ordinary = self.items.len() - self.items.partition_point(|item| item.pinned);
        let mut remaining = (self.storage.payload_mib << 20).saturating_sub(self.payload_bytes());
        let now = now();
        let before = self.items.len();
        // A repair is never grounds to evict a healthy record. Recheck against
        // current limits and arrivals, not the snapshot from the worker.
        self.isolated.retain(|meta| {
            let Some(item) = valid.remove(&meta.id) else {
                return true;
            };
            let expires = item.recorded.saturating_add(self.limits.days * 86400);
            if !item.pinned {
                if ordinary >= self.limits.ordinary || item.cost > remaining || expires <= now {
                    return true;
                }
                ordinary += 1;
                self.next_expiration = self.next_expiration.min(expires);
            }
            remaining = remaining.saturating_sub(item.cost);
            if item.thumbnail.is_some() {
                self.pixels += item.cost;
            } else {
                self.bytes += item.cost;
            }
            self.items.push(item);
            false
        });
        let restored = self.items.len() - before;
        if restored > 0 {
            self.items.sort_by_key(|item| !item.pinned);
            self.saved_revision = self.saved_revision.wrapping_add(1);
        }
        restored
    }

    // On a successful index retry, preserve the memory-only session as such.
    // Never let its temporary IDs alias committed or isolated originals.
    pub(in crate::clipboard) fn adopt_session(&mut self, session: &mut History) -> bool {
        if session.items.is_empty() {
            return true;
        }
        if self.items.len() + self.isolated.len() + session.items.len() > MAX_INDEX
            || self.next + session.items.len() > usize::MAX / 2
        {
            return false;
        }
        for item in &mut session.items {
            self.next += 1;
            item.id = self.next;
        }
        self.bytes += session.bytes;
        self.pixels += session.pixels;
        self.retired.append(&mut session.retired);
        session.items.append(&mut self.items);
        self.items = std::mem::take(&mut session.items);
        self.items.sort_by_key(|item| !item.pinned);
        true
    }
}

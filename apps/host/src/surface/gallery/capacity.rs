//! Optional PNG budget. It is advisory only. No background scans or deletes.
use super::*;

const KEY: &str = "ScreenshotHistoryAlertMiB";
pub const CAPACITIES: [u32; 7] = [0, 256, 512, 1024, 2048, 4096, 8192];
const MOVED: &str = "截图历史目录已切换，请刷新";

pub fn capacity_mib() -> u32 {
    preferences::get(KEY)
        .filter(|n| CAPACITIES.contains(n))
        .unwrap_or_default()
}
pub fn set_capacity_mib(value: u32) -> bool {
    CAPACITIES.contains(&value) && preferences::set(KEY, value)
}

fn matches_folder(id: &DirectoryId, folder: &Folder) -> bool {
    id.namespace == folder.prefix
        && directory(false)
            .as_ref()
            .is_ok_and(|current| current == folder)
        && Identity::directory(&folder.path)
            .is_ok_and(|now| now.volume == id.volume && now.index == id.index)
}

#[derive(Clone)]
pub struct Cleanup {
    directory: DirectoryId,
    items: Vec<Item>,
    blocked: usize,
    bytes: u64,
    versions: usize,
}

impl Cleanup {
    /// In-memory view model only. Keep an intentionally mismatched namespace
    /// so these items can never pass the folder check for actual removal.
    #[cfg(feature = "ui-test-fixtures")]
    pub fn synthetic(items: Vec<Item>) -> Self {
        assert!(
            items
                .iter()
                .all(|i| i.folder.path == Path::new("synthetic\0gallery"))
        );
        Self {
            directory: DirectoryId {
                volume: 0,
                index: 0,
                namespace: "not-a-gallery".into(),
            },
            bytes: items.iter().map(Item::document_bytes).sum(),
            versions: items.iter().map(Item::version_count).sum(),
            blocked: 0,
            items,
        }
    }

    /// Input is newest first. A capacity preview chooses the oldest
    /// available whole documents until the specified amount can be freed.
    pub fn preview(
        directory: DirectoryId,
        items: Vec<Item>,
        goal: Option<u64>,
    ) -> Result<Self, &'static str> {
        let mut plan = Self {
            directory,
            items: Vec::new(),
            blocked: 0,
            bytes: 0,
            versions: 0,
        };
        for item in items.into_iter().rev() {
            if goal.is_some_and(|amount| plan.bytes >= amount) {
                break;
            }
            if !matches_folder(&plan.directory, &item.folder) {
                return Err(MOVED);
            }
            if !item.available_for_cleanup() {
                plan.blocked += 1;
                continue;
            }
            plan.bytes = plan.bytes.saturating_add(item.document_bytes());
            plan.versions += item.version_count();
            plan.items.push(item);
        }
        Ok(plan)
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn versions(&self) -> usize {
        self.versions
    }
    pub fn blocked(&self) -> usize {
        self.blocked
    }

    /// Removing referenced documents is a subtraction from the reviewed
    /// snapshot. A space target must never cause another row to be selected.
    pub fn exclude(&mut self, ids: &std::collections::HashSet<&str>) {
        self.items.retain(|item| !ids.contains(item.document_id()));
        self.bytes = self.items.iter().map(Item::document_bytes).sum();
        self.versions = self.items.iter().map(Item::version_count).sum();
    }

    /// Re-open all files once more after the confirmation prompt. If any
    /// changed, propose a new review limited to the same original documents.
    /// Never authorize that replacement using the old confirmation.
    pub fn recheck(&self) -> Result<Option<Self>, &'static str> {
        for item in &self.items {
            if !matches_folder(&self.directory, &item.folder) {
                return Err(MOVED);
            }
            if !item.available_for_cleanup() {
                let latest = listing(true)?;
                if latest.directory.as_ref() != Some(&self.directory) {
                    return Err(MOVED);
                }
                let mut by_id: std::collections::HashMap<_, _> = latest
                    .items
                    .into_iter()
                    .map(|v| (v.document_id().to_owned(), v))
                    .collect();
                let fresh: Vec<_> = self
                    .items
                    .iter()
                    .rev()
                    .filter_map(|old| {
                        by_id
                            .remove(old.document_id())
                            .filter(|v| v.same_document(old))
                    })
                    .collect();
                let skipped = self.items.len() - fresh.len();
                let mut plan = Self::preview(self.directory.clone(), fresh, None)?;
                plan.blocked += self.blocked + skipped;
                return Ok(Some(plan));
            }
        }
        Ok(None)
    }

    /// Execute only the approved snapshot. A new lock, missing dependency,
    /// or changed version never causes a different document to be selected.
    pub fn remove(self) -> std::collections::HashSet<u64> {
        let mut removed = std::collections::HashSet::new();
        for item in self.items {
            if !matches_folder(&self.directory, &item.folder) || !item.remove() {
                break;
            }
            removed.insert(item.thumbnail_token());
        }
        removed
    }
}

impl Item {
    /// A single-item reference lookup also includes old versions. It must
    /// work on a read-only library, so avoid requiring DELETE access here.
    pub fn references_current(&self) -> bool {
        let Some(versions) = self.revisions() else {
            return false;
        };
        let items = self.previous.iter().chain(std::iter::once(self));
        items.clone().all(|v| v.original().is_some())
            && versions
                .iter()
                .copied()
                .eq(items.map(|v| v.version).filter(|&v| v > 1))
    }
}

#[test]
fn excluding_linked_items_never_tops_up_and_rechecking_detects_another_revision() {
    let mut png = vec![];
    save::encode_frame((1, 1, &[0, 0, 0, 255]), false, true, &mut png).unwrap();
    let sample = thumbnail::PngFixture::new(1, 1, &png);
    let folder = sample.path.parent().unwrap();
    for n in 2..=4 {
        fs::write(
            folder.join(format!("HN1-{n:020}-20261220000000-region-1-1.png")),
            &png,
        )
        .unwrap();
    }
    let initial = listing(true).unwrap();
    let mut p = Cleanup::preview(
        initial.directory.unwrap(),
        initial.items,
        Some(png.len() as u64 * 2),
    )
    .unwrap();
    assert_eq!(p.items.len(), 2);
    let first = p.items[0].document_id().to_owned();
    let second = p.items[1].clone();
    p.exclude(&std::collections::HashSet::from([first.as_str()]));
    assert_eq!(
        (p.items.len(), p.versions, p.bytes),
        (1, 1, png.len() as u64)
    );
    assert!(p.items[0].same_file(&second));
    assert!(p.recheck().unwrap().is_none());
    assert!(second.references_current());
    fs::write(
        folder.join(format!("{}-v00000002.png", second.document_id())),
        &png,
    )
    .unwrap();
    assert!(!second.references_current());
    let mut next = p.recheck().unwrap().unwrap();
    assert_eq!(
        (next.items.len(), next.versions, next.bytes),
        (1, 2, png.len() as u64 * 2)
    );
    assert_eq!(next.items[0].version, 2);
    assert!(next.items[0].references_current());
    next.exclude(&std::collections::HashSet::from([second.document_id()]));
    assert_eq!((next.items.len(), next.versions, next.bytes), (0, 0, 0));
}

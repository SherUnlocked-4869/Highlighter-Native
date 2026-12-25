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

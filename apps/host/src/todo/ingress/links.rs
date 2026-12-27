//! Reverse lookup for an explicit gallery action. Never save another index
//! containing task titles, image paths or file identities.
use crate::{
    gallery::Item,
    todo::{self, Board, Task},
};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureLink {
    pub document: String,
    pub version: u32,
    pub task: u64,
    pub done: bool,
    pub trash: bool,
    pub title: Option<String>,
}

/// Read the saved board once, on the caller's worker. The caller must use a
/// fresh gallery snapshot and recheck both sources at deletion time.
pub fn capture_links(items: &[Item], titles: bool) -> Result<Vec<CaptureLink>, String> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    capture_links_in(items, titles, &todo::load()?)
}

pub(crate) fn capture_links_in(
    items: &[Item],
    titles: bool,
    board: &Board,
) -> Result<Vec<CaptureLink>, String> {
    let mut by_id: HashMap<&str, Vec<&Task>> = HashMap::new();
    for task in &board.tasks {
        if let Some(reference) = &task.reference
            && reference.kind == "截图历史"
            && reference.offset_ms.is_none()
            && let Some((id, _)) = reference.target.split_once('|')
        {
            by_id.entry(id).or_default().push(task);
        }
    }
    let mut links = Vec::new();
    if by_id.is_empty() {
        return Ok(links);
    }
    for item in items {
        for index in 0..item.version_count() {
            let version = item.entry_at(index).ok_or("截图版本已变化，请重新核对")?;
            let Some(tasks) = by_id.get(version.id()) else {
                continue;
            };
            // The name only narrows candidates. Match the full saved identity
            // so a restored file with identical dimensions never inherits links.
            let key = version.reference_key()?;
            for task in tasks {
                if task.reference.as_ref().is_some_and(|r| r.target == key) {
                    links.push(CaptureLink {
                        document: item.document_id().to_owned(),
                        version: version.version,
                        task: task.id,
                        done: task.done.is_some(),
                        trash: task.trash.is_some(),
                        title: (titles && !board.hide_title).then(|| task.title.clone()),
                    });
                }
            }
        }
    }
    links.sort_unstable_by(|a, b| {
        (&a.document, a.version, a.task).cmp(&(&b.document, b.version, b.task))
    });
    links.dedup();
    Ok(links)
}

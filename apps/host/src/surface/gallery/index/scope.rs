//! HTX1 remains readable by older builds. Keep only dimensions and flags,
//! bound to both the PNG and exact saved index in this process, never text.
use super::*;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OcrScope {
    pub original: (u32, u32),
    pub sampled: (u32, u32),
    pub truncated: bool,
    pub careful: bool,
}

impl OcrScope {
    pub fn scaled(&self) -> bool {
        self.sampled != self.original
    }
}

pub(super) fn dimensions(w: u32, h: u32, careful: bool) -> Result<(u32, u32), &'static str> {
    if careful {
        return crate::local_ocr::Image::target_size(w, h);
    }
    let long = w.max(h);
    if w == 0 || h == 0 {
        return Err("截图尺寸无效");
    }
    let scale =
        |n: u32| ((u64::from(n) * u64::from(long.min(2048))) / u64::from(long)).max(1) as u32;
    Ok((scale(w), scale(h)))
}

#[derive(Clone, Copy)]
struct Record {
    png: Identity,
    index: (u64, Identity),
    scope: OcrScope,
}
type Recent = HashMap<(u32, u64), Record>;
static RECENT: LazyLock<Mutex<Recent>> = LazyLock::new(Mutex::default);

fn key(item: &Item) -> (u32, u64) {
    (item.file.volume, item.file.index)
}

pub(super) fn remember(item: &Item, side: &Path, scope: OcrScope) {
    if item.file.index == 0 || item.file.changed == 0 {
        return;
    }
    if let Ok(index) = stamp(side)
        && index.1.index != 0
        && index.1.changed != 0
    {
        let record = Record {
            png: item.file,
            index,
            scope,
        };
        let mut records = RECENT.lock().unwrap_or_else(|e| e.into_inner());
        // Bounded even when a long-running session rotates thousands of files.
        if records.len() >= 2048
            && !records.contains_key(&key(item))
            && let Some(id) = records.keys().next().copied()
        {
            records.remove(&id);
        }
        records.insert(key(item), record);
    }
}

pub(super) fn recalled(item: &Item, file: &fs::File) -> Option<OcrScope> {
    let record = RECENT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key(item))
        .copied()?;
    (record.png == item.file && Identity::read(file, false).ok()? == record.index)
        .then_some(record.scope)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detail_uses_the_existing_six_band_budget() {
        assert_eq!(dimensions(1080, 14040, false), Ok((157, 2048)));
        assert_eq!(dimensions(1080, 14040, true), Ok((830, 10800)));
        for (w, h) in [(640, 480), (320, 16384), (4000, 3000), (2, 24000)] {
            let size = dimensions(w, h, true).unwrap();
            assert_eq!(dimensions(size.0, size.1, true), Ok(size));
            assert!(size.0 <= w && size.1 <= h && size.1 <= 10800);
        }
        assert!(dimensions(0, 0, true).is_err());
        assert!(dimensions(0, 0, false).is_err());
    }
}

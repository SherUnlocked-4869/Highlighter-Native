//! One local text index per flattened capture. A pending request exists only
//! in the page's queue, so a restart cannot leave a permanent "running" badge.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
mod search;
pub use search::OcrSearch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ocr {
    Missing,
    Failed,
    Empty,
    Done(usize),
}
impl Ocr {
    pub fn missing(self) -> bool {
        matches!(self, Self::Missing | Self::Failed)
    }
}

const HEADER: usize = 24;
const MAX_BYTES: u64 = HEADER as u64 + 60_000;
const FAIL: u32 = u32::MAX;
pub fn index_access() -> Result<(), &'static str> {
    if !enabled() {
        return Err("截图历史已关闭，未识别");
    }
    super::super::ocr::allowed(false)
}

impl Item {
    fn stamp(&self, path: &Path) -> Option<[u8; 20]> {
        if stamp(path).ok()? != (self.bytes, self.file) {
            return None;
        }
        let mut stamp = [0u8; 20];
        stamp[..4].copy_from_slice(b"HTX1");
        stamp[4..12].copy_from_slice(&self.bytes.to_le_bytes());
        stamp[12..].copy_from_slice(&self.file.modified.to_le_bytes());
        Some(stamp)
    }
    fn index_file(&self, path: &Path) -> Option<(fs::File, Ocr)> {
        let side = path.with_extension("ocr");
        if self.replaced && stamp(&side).ok()?.1.changed <= self.file.changed {
            return None;
        }
        let bytes = regular(&side).ok()?;
        if !(HEADER as u64..=MAX_BYTES).contains(&bytes) {
            return None;
        }
        let mut file = fs::File::open(side).ok()?;
        let mut header = [0; HEADER];
        file.read_exact(&mut header).ok()?;
        if header[..20] != self.stamp(path)? {
            return None;
        }
        let count = u32::from_le_bytes(header[20..].try_into().ok()?);
        let body = bytes - HEADER as u64;
        let status = match count {
            0 if body == 0 => Ocr::Empty,
            FAIL if body == 0 => Ocr::Failed,
            n @ 1..=20_000 if (n as u64..=n as u64 * 3).contains(&body) => Ocr::Done(n as usize),
            _ => return None,
        };
        Some((file, status))
    }
    pub(super) fn index_status(&self, path: &Path) -> Ocr {
        self.index_file(path)
            .map_or(Ocr::Missing, |(_, status)| status)
    }
    // The grid reads only the 24-byte header. The body is opened on a
    // background search and discarded after checking this one record.
    pub fn matches_ocr(&self, query: &str) -> bool {
        if !matches!(self.ocr, Ocr::Done(_)) || query.is_empty() {
            return false;
        }
        let Ok(path) = self.path("png") else {
            return false;
        };
        self.check_text(&path, query)
            .is_some_and(|(matched, _)| matched)
    }
    // None means unknown. Only a complete, valid body can prove a miss.
    fn check_text(&self, path: &Path, query: &str) -> Option<(bool, (u64, Identity))> {
        let (file, Ocr::Done(n)) = self.index_file(path)? else {
            return None;
        };
        let id = Identity::read(&file, false).ok()?;
        let mut text = String::with_capacity(n);
        file.take(MAX_BYTES).read_to_string(&mut text).ok()?;
        if text.encode_utf16().count() != n || stamp(&path.with_extension("ocr")).ok()? != id {
            return None;
        }
        Some((matches_text(&text, query), id))
    }
    fn recognize(&self, cancel: &AtomicBool) -> Result<String, &'static str> {
        const SIDE: u32 = 2048;
        let long = self.width.max(self.height);
        let scale =
            |n: u32| ((u64::from(n) * u64::from(long.min(SIDE))) / u64::from(long)).max(1) as u32;
        let (w, h) = (scale(self.width), scale(self.height));
        let mut gray = Vec::with_capacity((w * h) as usize);
        // Average each source rectangle instead of losing thin glyphs to nearest-neighbour sampling.
        let mut sums = vec![0u64; w as usize];
        let mut row_start = 0;
        let mut row = 0usize;
        self.rgb_rows(|y, rgb| {
            if cancel.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if long <= SIDE {
                gray.extend(rgb.as_chunks::<3>().0.iter().map(|&[r, g, b]| {
                    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
                }));
                return Ok(());
            }
            let mut start = 0;
            for (i, total) in sums.iter_mut().enumerate() {
                let end = (i + 1) * self.width as usize / w as usize;
                for &[r, g, b] in rgb[start * 3..end * 3].as_chunks::<3>().0 {
                    *total +=
                        (77 * u64::from(r) + 150 * u64::from(g) + 29 * u64::from(b) + 128) >> 8;
                }
                start = end;
            }
            if y + 1 == ((row + 1) * self.height as usize / h as usize) as u32 {
                let mut start = 0;
                for (i, total) in sums.iter_mut().enumerate() {
                    let end = (i + 1) * self.width as usize / w as usize;
                    let size = (end - start) as u64 * u64::from(y + 1 - row_start);
                    gray.push(((*total + size / 2) / size) as u8);
                    *total = 0;
                    start = end;
                }
                row_start = y + 1;
                row += 1;
            }
            Ok(())
        })
        .map_err(|_| "无法读取历史截图")?;
        index_access()?;
        super::super::ocr::history_text(w, h, gray, cancel)
    }

    pub fn index_text(&mut self, cancel: &AtomicBool) -> Result<String, &'static str> {
        // A just-closed page can still be releasing its recognizer.
        static ACTIVE: Mutex<()> = Mutex::new(());
        let _job = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        const GONE: &str = "截图已删除或变更";
        index_access()?;
        if cancel.load(Ordering::Acquire) {
            return Err("已取消");
        }
        let path = self.original().ok_or(GONE)?;
        let stamp = self.stamp(&path).ok_or(GONE)?;
        let result = self.recognize(cancel);
        // A cancelled request must not turn a missing index into a persisted failure.
        if cancel.load(Ordering::Acquire) {
            return Err("已取消");
        }
        index_access()?;
        if self.original().as_ref() != Some(&path) || self.stamp(&path) != Some(stamp) {
            return Err(GONE);
        }
        let side = path.with_extension("ocr");
        let count = result
            .as_ref()
            .map_or(FAIL, |text| text.encode_utf16().count() as u32);
        export::file::write_to(side.clone(), |mut out| {
            out.write_all(&stamp)?;
            out.write_all(&count.to_le_bytes())?;
            if let Ok(text) = &result {
                out.write_all(text.as_bytes())?;
            }
            out.flush()
        })?;
        // Deletion or normal gallery eviction may race the last rename.
        if self.stamp(&path) != Some(stamp) {
            if regular(&side).is_ok() {
                let _ = fs::remove_file(side);
            }
            return Err(GONE);
        }
        self.ocr = match count {
            0 => Ocr::Empty,
            FAIL => Ocr::Failed,
            n => Ocr::Done(n as usize),
        };
        result
    }
}

fn ignores_spaces(query: &str) -> bool {
    query
        .chars()
        .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch))
}

// Windows OCR can insert spaces between individual Chinese characters.
pub fn matches_text(text: &str, query: &str) -> bool {
    !query.is_empty()
        && (text.to_lowercase().contains(query)
            || ignores_spaces(query)
                && text
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .to_lowercase()
                    .contains(
                        &query
                            .chars()
                            .filter(|c| !c.is_whitespace())
                            .collect::<String>(),
                    ))
}

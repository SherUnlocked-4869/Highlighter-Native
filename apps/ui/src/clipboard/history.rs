//! Only entries collected by the opted-in listener are eligible for storage.
pub(super) mod archive;
pub(super) mod cleanup;
use super::formats::{Bitmap, Content};
use platform_win::{locale::tr, tr_format};
use gpui::{AppContext, RenderImage};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use highlighter_host::home::{ClipboardLimits, ClipboardStorage};
#[cfg(test)]
const MAX_ITEMS: usize = 500;
// Bound index size independently of the user-selected limit on ordinary rows.
const MAX_INDEX: usize = highlighter_host::settings::data::clipboard_index::MAX_ROWS;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_PIXELS: usize = 64 * 1024 * 1024;
const MAX_OCR_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    All,
    Text,
    Link,
    Image,
    Files,
    #[cfg(test)]
    Pinned,
}
impl Category {
    pub const TABS: [Self; 5] = [Self::All, Self::Text, Self::Link, Self::Image, Self::Files];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Text => "文本",
            Self::Link => "链接",
            Self::Image => "图片",
            Self::Files => "文件",
            #[cfg(test)]
            Self::Pinned => "置顶",
        }
    }

    pub fn shortcut(key: &str) -> Option<Self> {
        let [digit @ b'1'..=b'5'] = key.as_bytes() else {
            return None;
        };
        Some(Self::TABS[usize::from(digit - b'1')])
    }

    fn matches(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            #[cfg(test)]
            Self::Pinned => item.pinned,
            kind => item.kind() == kind,
        }
    }
}

// GPUI's RenderImage consumes top-down BGRA. Only sample pixels needed
// for display, including when the source is a large 4K bitmap.
pub(super) fn scaled(image: &Bitmap, edge: u32) -> Arc<RenderImage> {
    let (w, h) = (image.width(), image.height());
    let divisor = w.max(h).max(edge);
    let scale = |v: u32| (u64::from(v) * u64::from(edge) / u64::from(divisor)).max(1) as u32;
    let (width, height) = (scale(w), scale(h));
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let at = |n: u32, dim: u32, full: u32| {
        ((u64::from(n) * 2 + 1) * u64::from(full) / (u64::from(dim) * 2)) as usize
    };
    for y in 0..height {
        let row = at(y, height, h) * w as usize;
        for x in 0..width {
            let i = 4 * (row + at(x, width, w));
            pixels.extend_from_slice(&image.pixels()[i..i + 4]);
        }
    }
    let data = image::RgbaImage::from_raw(width, height, pixels).expect("one BGRA tuple per pixel");
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn title(text: &str) -> String {
    text.chars()
        .take(110)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

// One temporary buffer for the entire query. Do not keep a second copy of
// clipboard text, file paths or recognized text in the history.
struct Search {
    query: String,
    verbatim: bool,
    scratch: String,
}

pub(super) fn verbatim_query(query: &str) -> bool {
    // Chinese and numeric searches need no conversion. The combining
    // dot can also be produced by the lowercase expansion of capital İ.
    !query.chars().any(|c| c.is_lowercase() || c == '\u{307}')
}

impl Search {
    fn new(query: &str) -> Self {
        let query = query.trim().to_lowercase();
        let verbatim = verbatim_query(&query);
        Self {
            query,
            verbatim,
            scratch: String::new(),
        }
    }

    fn contains(&mut self, text: &str) -> bool {
        let exact = text.contains(&self.query);
        if self.verbatim || exact {
            return exact;
        }
        self.scratch.clear();
        if text.is_ascii() {
            if !self.query.is_ascii() {
                return false;
            }
            self.scratch.push_str(text);
            self.scratch.make_ascii_lowercase();
        } else if text.contains('Σ') {
            // Final sigma is contextual and cannot use per-character casing.
            return text.to_lowercase().contains(&self.query);
        } else {
            self.scratch.reserve(text.len());
            self.scratch
                .extend(text.chars().flat_map(char::to_lowercase));
        }
        self.scratch.contains(&self.query)
    }
}

// Session-only images share their original pixels. A persisted item has no
// source here and receives its disposable display copy on demand instead.
struct ImageTile {
    source: Option<Bitmap>,
    edge: u32,
    rendered: OnceLock<Arc<RenderImage>>,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Thumbnail(Option<Box<ImageTile>>);

impl Thumbnail {
    fn new(source: Option<Bitmap>) -> Self {
        Self(Some(Box::new(ImageTile {
            source,
            edge: 240,
            rendered: OnceLock::new(),
            failed: false,
        })))
    }
    pub(super) fn is_some(&self) -> bool {
        self.0.is_some()
    }
    pub(super) fn failed(&self) -> bool {
        self.0.as_ref().is_some_and(|tile| tile.failed)
    }
    pub(super) fn ready(&self) -> Option<&Arc<RenderImage>> {
        self.0.as_ref()?.rendered.get()
    }
    pub(super) fn as_ref(&self) -> Option<&Arc<RenderImage>> {
        let tile = self.0.as_ref()?;
        let Some(source) = &tile.source else {
            return tile.rendered.get();
        };
        Some(tile.rendered.get_or_init(|| {
            let image = scaled(source, tile.edge);
            super::capacity::cache_image(&image, true);
            image
        }))
    }
    fn release(&mut self) -> Option<Arc<RenderImage>> {
        let tile = self.0.as_mut()?;
        tile.failed = false;
        let image = tile.rendered.take()?;
        super::capacity::cache_image(&image, false);
        Some(image)
    }
}

pub(super) struct Item {
    pub id: usize,
    pub content: Content,
    pub pinned: bool,
    pub(super) recorded: u64,
    pub(super) source: Option<Arc<str>>,
    pub preview: Arc<str>,
    pub detail: String,
    pub thumbnail: Thumbnail,
    pub ocr: Option<Arc<str>>,
    ocr_key: Option<[u8; 2]>,
    cost: usize,
    digest: Option<[u8; 32]>,
    verified: Option<Content>,
}
fn link(value: &str) -> bool {
    let Some((scheme, rest)) = value.trim().split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !host.is_empty()
        && !rest.contains(char::is_whitespace)
        && !rest.contains(char::is_control)
}

impl Item {
    pub(super) fn image_label(&self, preview: bool) -> String {
        // Search keeps the original index. Relabel just the display metadata
        // without loading an archived image or editing its stored preview.
        let (width, height) = match &self.content {
            Content::Image(image) => (image.width(), image.height()),
            Content::Archived(photo) => photo.size(),
            _ => return self.preview.to_string(),
        };
        let mut parts = vec![tr_format!(
            "图片  {width} × {height}", "Image  {width} × {height}", "圖片  {width} × {height}"
        )];
        if !preview && let Some(source) = &self.source {
            parts.push(source.to_string());
        }
        if let Some(time) = super::native::recorded_time(self.recorded) {
            parts.push(if preview {
                tr_format!("创建于 {time}", "Created {time}", "建立於 {time}")
            } else {
                time
            });
        }
        if preview && let Some(source) = &self.source {
            parts.push(source.to_string());
        }
        if self.pinned {
            parts.push(tr("已置顶").into());
        }
        parts.join(" · ")
    }
    pub(super) fn detail_label(&self) -> String {
        self.text_label(false)
    }
    pub(super) fn text_label(&self, row: bool) -> String {
        let mut parts = Vec::new();
        if self.pinned && !row {
            parts.push(tr("已置顶").into());
        }
        if row {
            let count = match &self.content {
                Content::Files(paths) => paths.len(),
                Content::Saved(record) if record.kind() == Category::Files => record.count(),
                _ => 0,
            };
            if count > 1 {
                parts.push(tr_format!("{count} 个文件", "{count} files", "{count} 個檔案"));
            }
        }
        if let Some(source) = &self.source {
            parts.push(source.to_string());
        }
        if let Some(time) = super::native::recorded_time(self.recorded) {
            parts.push(time);
        }
        parts.push(if self.cost >= 1024 * 1024 {
            format!("{:.1} MiB", self.cost as f64 / 1048576.)
        } else if self.cost >= 10 * 1024 {
            format!("{:.0} KiB", self.cost as f64 / 1024.)
        } else if self.cost >= 1024 {
            format!("{:.1} KiB", self.cost as f64 / 1024.)
        } else {
            format!("{} B", self.cost)
        });
        parts.join(" · ")
    }
    pub fn stamp(&self) -> &'static str {
        match self.kind() {
            Category::Image => "IMG",
            Category::Files => "FIL",
            Category::Link => "URL",
            _ => "TXT",
        }
    }
    pub fn kind(&self) -> Category {
        match &self.content {
            Content::Text(t) if link(t) => Category::Link,
            Content::Text(_) => Category::Text,
            Content::Image(_) | Content::Archived(_) => Category::Image,
            Content::Files(_) => Category::Files,
            Content::Saved(record) => record.kind(),
        }
    }
    pub fn new(content: Content) -> Result<Self, &'static str> {
        let (cost, preview, detail, thumbnail): (usize, Arc<str>, String, Thumbnail) =
            match &content {
                Content::Text(text) => {
                    if text.trim().is_empty() {
                        return Err("已跳过空白文字");
                    }
                    (
                        text.len(),
                        title(text).into(),
                        format!(
                            "{}  ·  {} 字符",
                            if link(text) { "链接" } else { "文本" },
                            text.chars().count()
                        ),
                        Thumbnail::default(),
                    )
                }
                Content::Files(paths) => {
                    let head = paths.first().ok_or("未找到文件路径")?;
                    let name = head
                        .rsplit(['\\', '/'])
                        .next()
                        .filter(|v| !v.is_empty())
                        .unwrap_or(head);
                    (
                        paths.iter().map(String::len).sum(),
                        title(name).into(),
                        format!("文件列表  ·  {} 项", paths.len()),
                        Thumbnail::default(),
                    )
                }
                Content::Saved(record) => {
                    let count = record.count();
                    let detail = match record.kind() {
                        Category::Text => format!("文本  ·  {count} 字符"),
                        Category::Link => format!("链接  ·  {count} 字符"),
                        Category::Files => format!("文件列表  ·  {count} 项"),
                        _ => return Err("无法读取原记录，历史已保留"),
                    };
                    (
                        record.cost(),
                        record.preview(),
                        detail,
                        Thumbnail::default(),
                    )
                }
                Content::Image(_) | Content::Archived(_) => {
                    let (width, height, source) = match &content {
                        Content::Image(img) => (img.width(), img.height(), Some(img.clone())),
                        Content::Archived(photo) => {
                            let (width, height) = photo.size();
                            (width, height, None)
                        }
                        _ => unreachable!(),
                    };
                    let bytes = width as usize * height as usize * 4;
                    (
                        bytes,
                        format!("图片  {width} × {height}").into(),
                        format!("位图  ·  {:.1} MiB", bytes as f64 / 1048576.),
                        Thumbnail::new(source),
                    )
                }
            };
        Ok(Self {
            id: 0,
            digest: archive::fingerprint(&content),
            content,
            pinned: false,
            recorded: 0,
            source: None,
            preview,
            detail,
            thumbnail,
            ocr: None,
            ocr_key: None,
            cost,
            verified: None,
        })
    }
    fn matches(&self, search: &mut Search) -> bool {
        search.query.is_empty()
            || search.contains(&self.detail)
            || match &self.content {
                Content::Text(t) => search.contains(t),
                Content::Image(_) | Content::Archived(_) => {
                    self.preview.contains(&search.query)
                        || self.ocr.as_ref().is_some_and(|text| search.contains(text))
                }
                Content::Files(paths) => paths.iter().any(|s| search.contains(s)),
                Content::Saved(_) => false,
            }
    }

    pub(super) fn tile_request(&self) -> Option<(archive::Photo, u32)> {
        let tile = self.thumbnail.0.as_ref()?;
        let Content::Archived(photo) = &self.content else {
            return None;
        };
        (!tile.failed && tile.rendered.get().is_none()).then(|| (photo.clone(), tile.edge))
    }

    // Digest and dimensions only narrow the candidates. As with resident
    // images, require equal normalized pixels before keeping pins/OCR/ID.
    pub(super) async fn verify_duplicate(
        &mut self,
        panel: &gpui::WeakEntity<super::Panel>,
        cx: &mut gpui::AsyncApp,
    ) {
        let Ok(candidates) = panel.update(cx, |view, _| {
            view.history
                .items
                .iter()
                .filter_map(|item| match (&item.content, &self.content) {
                    (Content::Archived(photo), Content::Image(image)) if photo.candidate(image) => {
                        Some(item.content.clone())
                    }
                    (Content::Saved(record), _) if record.candidate(self) => {
                        Some(item.content.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        if candidates.is_empty() {
            return;
        }
        let original = self.content.clone();
        self.verified = cx
            .background_spawn(async move {
                candidates
                    .into_iter()
                    .find(|candidate| match (candidate, &original) {
                        (Content::Archived(photo), Content::Image(image)) => {
                            photo.original().is_ok_and(|data| &data == image)
                        }
                        (Content::Saved(record), _) => {
                            record.original().is_ok_and(|data| data == original)
                        }
                        _ => false,
                    })
            })
            .await;
    }
    /// Release a removed row exactly once. Moving a duplicate or pin uses
    /// History::take instead so its rendered tile stays usable.
    fn retire(
        &mut self,
        bytes: &mut usize,
        pixels: &mut usize,
        retired: &mut Vec<Arc<RenderImage>>,
    ) {
        if self.thumbnail.is_some() {
            *pixels -= self.cost;
            if let Some(image) = self.thumbnail.release() {
                retired.push(image);
            }
        } else {
            *bytes -= self.cost;
        }
    }

    fn resident(&self) -> bool {
        match &self.content {
            Content::Archived(photo) => photo.pending(),
            Content::Saved(record) => record.pending(),
            _ => true,
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    items: Vec<Item>,
    isolated: Vec<archive::Meta>,
    notify: Option<archive::Notify>,
    // At most the active page window (150 IDs), never the entire archive.
    grid_slots: std::collections::HashMap<usize, AtomicUsize>,
    limits: ClipboardLimits,
    pub(super) storage: ClipboardStorage,
    pub(super) disk: Arc<AtomicUsize>,
    // An unreadable optional source table must not turn known applications
    // into eligible "unknown" records. The archive worker can invalidate it.
    sources_unavailable: Arc<AtomicBool>,
    next_expiration: u64,
    next: usize,
    pub(super) saved_revision: u64,
    bytes: usize,
    pixels: usize,
    pub retired: Vec<Arc<RenderImage>>,
}

impl History {
    pub(super) fn accept_tile(&mut self, id: usize, edge: u32, image: Option<Arc<RenderImage>>) {
        let Some(tile) = self
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .and_then(|i| i.thumbnail.0.as_mut())
        else {
            return;
        };
        if tile.edge != edge || tile.rendered.get().is_some() {
            return;
        }
        if let Some(image) = image {
            super::capacity::cache_image(&image, true);
            let _ = tile.rendered.set(image);
        } else {
            tile.failed = true;
        }
    }
    pub(super) fn has_thumbnails(&self) -> bool {
        self.items.iter().any(|item| {
            item.thumbnail
                .0
                .as_ref()
                .is_some_and(|tile| tile.rendered.get().is_some())
        })
    }
    // A grid keeps at most VIEW entries. Size tiles against that bound and
    // discard textures from retired pages, without decoding offscreen images.
    pub(super) fn trim_grid(&mut self, rows: &[usize]) {
        self.grid_slots.clear();
        self.grid_slots
            .extend(rows.iter().map(|&id| (id, AtomicUsize::new(usize::MAX))));
        let mut missing = rows.len();
        let budget = self.storage.thumbnails_mib << 20;
        let edge = ((budget / super::grid::VIEW / 4) as f64).sqrt().min(240.) as u32;
        for (index, item) in self.items.iter_mut().enumerate() {
            if self.pixels == 0 && missing == 0 {
                break;
            }
            let visible = self.grid_slots.get_mut(&item.id);
            let keep = visible.is_some();
            if let Some(slot) = visible {
                *slot.get_mut() = index;
                missing -= 1;
            }
            let Some(tile) = &mut item.thumbnail.0 else {
                continue;
            };
            let resize = tile.edge != edge;
            tile.edge = edge;
            if (resize || !keep)
                && let Some(thumb) = item.thumbnail.release()
            {
                self.retired.push(thumb);
            }
        }
    }
    pub(super) fn payload_bytes(&self) -> usize {
        self.bytes + self.pixels
    }
    pub(super) fn release_thumbnails(&mut self) {
        self.retired.extend(
            self.items
                .iter_mut()
                .filter_map(|item| item.thumbnail.release()),
        );
    }

    pub(super) fn counts(&self) -> usize {
        let pins = self.items.partition_point(|item| item.pinned);
        (1usize << 32) | (pins << 16) | (self.items.len() - pins)
    }
    pub(super) fn apply_limits(&mut self, limits: ClipboardLimits) -> bool {
        let changed = self.collect_failures();
        self.limits = limits;
        let now = archive::now();
        let age = limits.days * 86400;
        let mut ordinary = 0;
        let mut remaining = (self.storage.payload_mib << 20)
            .saturating_sub(self.items.iter().filter(|v| v.pinned).map(|v| v.cost).sum());
        let mut next = u64::MAX;
        let before = self.items.len();
        self.items.retain_mut(|item| {
            if item.pinned {
                return true;
            }
            let expires = if item.recorded == 0 {
                u64::MAX
            } else {
                item.recorded.saturating_add(age)
            };
            if now < expires && ordinary < limits.ordinary && item.cost <= remaining {
                ordinary += 1;
                remaining -= item.cost;
                next = next.min(expires);
                return true;
            }
            item.retire(&mut self.bytes, &mut self.pixels, &mut self.retired);
            false
        });
        self.next_expiration = next;
        changed || self.items.len() != before
    }
    pub(super) fn expire(&mut self) -> bool {
        self.next_expiration <= archive::now() && self.apply_limits(self.limits)
    }
    pub(super) fn recorded(&mut self, id: usize, source: Option<Arc<str>>, persistent: bool) {
        if let Some(item) = self.items.iter_mut().find(|v| v.id == id) {
            // A duplicate may be copied from a different application. Unknown
            // provenance must clear the prior association, even in the same second.
            if matches!(item.content, Content::Saved(_)) {
                self.saved_revision = self.saved_revision.wrapping_add(1);
            }
            item.source = source;
            let Some(notify) = self.notify.as_ref().filter(|_| persistent) else {
                return;
            };
            if matches!(item.content, Content::Text(_) | Content::Files(_)) {
                if archive::Record::offload(item, None, notify).is_some() {
                    self.saved_revision = self.saved_revision.wrapping_add(1);
                }
            }
            if let Content::Image(image) = &item.content
                && let Some(photo) = archive::Photo::new(id, image, notify)
            {
                item.content = Content::Archived(photo);
                if let Some(tile) = item.thumbnail.0.as_mut() {
                    tile.source = None;
                }
            }
            item.recorded = archive::now();
            self.next_expiration = self
                .next_expiration
                .min(item.recorded.saturating_add(self.limits.days * 86400));
        }
    }
    pub(super) fn cached_ocr(&self, id: usize, key: [u8; 2]) -> Option<Arc<str>> {
        self.get(id)
            .filter(|item| item.ocr_key == Some(key))?
            .ocr
            .clone()
    }

    // A re-read with changed settings replaces the search text only after
    // success. Failed or cancelled attempts preserve the previous index.
    pub(super) fn replace_ocr(&mut self, id: usize, key: [u8; 2], text: Option<Arc<str>>) {
        let Some(item) = self.items.iter_mut().find(|i| i.id == id) else {
            return;
        };
        if item.ocr.take().is_some() && let Some(base) = item.detail.strip_suffix("  ·  已识字") {
            item.detail.truncate(base.len());
        }
        item.ocr_key = Some(key);
        if let Some(text) = text {
            self.remember_ocr(id, text);
        }
    }

    // Never evict a user item just to cache OCR output.
    pub fn remember_ocr(&mut self, id: usize, text: Arc<str>) -> bool {
        let used: usize = self
            .items
            .iter()
            .filter_map(|i| i.ocr.as_ref())
            .map(|s| s.len())
            .sum();
        if text.is_empty() || text.len() > MAX_OCR_BYTES.saturating_sub(used) {
            return false;
        }
        let Some(item) = self.items.iter_mut().find(|i| i.id == id) else {
            return false;
        };
        if item.kind() != Category::Image || item.ocr.is_some() {
            return false;
        }
        item.ocr = Some(text);
        item.detail.push_str("  ·  已识字");
        true
    }
    pub fn get(&self, id: usize) -> Option<&Item> {
        // A listener may have moved the saved record. Reuse a position only
        // when its immutable ID still matches, otherwise repair it on demand.
        let slot = self.grid_slots.get(&id);
        if let Some(slot) = slot
            && let Some(item) = self.items.get(slot.load(Ordering::Relaxed))
            && item.id == id
        {
            return Some(item);
        }
        let (index, item) = self.items.iter().enumerate().find(|(_, v)| v.id == id)?;
        if let Some(slot) = slot {
            slot.store(index, Ordering::Relaxed);
        }
        Some(item)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn filtered(&self, query: &str) -> Vec<usize> {
        self.filter(query, Category::All).0
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn filter(
        &self,
        query: &str,
        category: Category,
    ) -> (Vec<usize>, [usize; Category::TABS.len()]) {
        self.filter_view(query, category, false, |_| false)
    }
    pub(super) fn sources(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter_map(|i| i.source.as_deref())
            .collect()
    }
    pub(super) fn sources_unavailable(&self) -> bool {
        self.sources_unavailable.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(super) fn records(
        &self,
        category: Category,
        pinned_only: bool,
    ) -> Vec<(usize, archive::Record)> {
        self.records_in(category, pinned_only, &Default::default())
    }
    pub(super) fn records_in(
        &self,
        category: Category,
        pinned_only: bool,
        scope: &super::filters::Scope,
    ) -> Vec<(usize, archive::Record)> {
        // Preserve display order within each group. Other categories still
        // participate in counts and can reuse the finished search.
        let mut visible = Vec::new();
        let mut other = Vec::new();
        for item in &self.items {
            let Content::Saved(record) = &item.content else {
                continue;
            };
            if !scope.matches(item) {
                continue;
            }
            let group = if (!pinned_only || item.pinned) && category.matches(item) {
                &mut visible
            } else {
                &mut other
            };
            group.push((item.id,record.clone()));
        }
        visible.append(&mut other);
        visible
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn filter_view(
        &self,
        query: &str,
        category: Category,
        pinned_only: bool,
        saved_match: impl Fn(usize) -> bool,
    ) -> (Vec<usize>, [usize; Category::TABS.len()]) {
        self.filter_in(
            &Default::default(),
            query,
            category,
            pinned_only,
            saved_match,
        )
    }
    pub(super) fn filter_in(
        &self,
        scope: &super::filters::Scope,
        query: &str,
        category: Category,
        pinned_only: bool,
        saved_match: impl Fn(usize) -> bool,
    ) -> (Vec<usize>, [usize; Category::TABS.len()]) {
        let mut search = Search::new(query);
        let mut counts = [0; Category::TABS.len()];
        let mut rows = Vec::with_capacity(self.len());
        for item in self.items.iter().filter(|item| {
            scope.matches(item)
                && (!pinned_only || item.pinned)
                && (item.matches(&mut search)
                    || matches!(item.content, Content::Saved(_)) && saved_match(item.id))
        }) {
            counts[Category::All as usize] += 1;
            counts[item.kind() as usize] += 1;
            if category.matches(item) {
                rows.push(item.id);
            }
        }
        (rows, counts)
    }
    fn duplicate(&self, incoming: &Item) -> Option<&Item> {
        self.items.iter().find(|v| {
            v.cost == incoming.cost
                && (v.content == incoming.content || Some(&v.content) == incoming.verified.as_ref())
        })
    }
    #[cfg(test)]
    fn accepts(&self, category: Category, incoming: &Item) -> bool {
        category.matches(self.duplicate(incoming).unwrap_or(incoming))
    }
    fn take(&mut self, id: usize) -> Option<Item> {
        let index = self.items.iter().position(|item| item.id == id)?;
        let item = self.items.remove(index);
        *self.used(item.thumbnail.is_some()) -= item.cost;
        Some(item)
    }
    pub fn remove(&mut self, id: usize) -> Option<Item> {
        let mut item = self.take(id)?;
        if let Some(thumb) = item.thumbnail.release() {
            self.retired.push(thumb);
        }
        Some(item)
    }
    fn used(&mut self, image: bool) -> &mut usize {
        if image {
            &mut self.pixels
        } else {
            &mut self.bytes
        }
    }
    fn place(&mut self, item: Item) {
        let index = if item.pinned {
            0
        } else {
            self.items.partition_point(|v| v.pinned)
        };
        *self.used(item.thumbnail.is_some()) += item.cost;
        self.items.insert(index, item);
    }
    pub fn pin(&mut self, id: usize) {
        if let Some(mut item) = self.take(id) {
            item.pinned = !item.pinned;
            if !item.pinned && item.recorded != 0 {
                item.recorded = archive::now();
                if matches!(item.content, Content::Saved(_)) {
                    self.saved_revision = self.saved_revision.wrapping_add(1);
                }
            }
            self.place(item);
            self.apply_limits(self.limits);
        }
    }
    pub fn clear_unpinned(&mut self) {
        self.clear_scope(false);
    }
    pub(super) fn clear_scope(&mut self, all: bool) {
        self.collect_failures();
        let start = if all {
            0
        } else {
            self.items.partition_point(|i| i.pinned)
        };
        for mut item in self.items.drain(start..) {
            item.retire(&mut self.bytes, &mut self.pixels, &mut self.retired);
        }
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn add(&mut self, text: String) -> Result<usize, &'static str> {
        self.insert(Item::new(Content::Text(text))?)
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn insert(&mut self, incoming: Item) -> Result<usize, &'static str> {
        self.insert_preserving(incoming, None)
    }
    pub fn insert_preserving(
        &mut self,
        incoming: Item,
        preserve: Option<usize>,
    ) -> Result<usize, &'static str> {
        self.store(
            incoming,
            |v| v.pinned || Some(v.id) == preserve,
            "容量不足，已保留选中项和置顶项，请移除不需要的条目",
            None,
        )
    }
    #[cfg(test)]
    fn insert_direct(&mut self, incoming: Item, query: &str) -> Result<usize, &'static str> {
        self.insert_direct_in(incoming, query, Category::All)
    }
    // A direct offer must be immediately visible and must never evict data
    // the user already has in the panel, even if it is not pinned.
    pub(super) fn insert_visible(
        &mut self,
        incoming: Item,
        query: &str,
        category: Category,
        pinned_only: bool,
        scope: &super::filters::Scope,
    ) -> Result<usize, &'static str> {
        if scope.active() && !scope.matches(self.duplicate(&incoming).unwrap_or(&incoming)) {
            return Err("与来源或时间筛选不符，请清除筛选后重新发送");
        }
        if pinned_only && !self.duplicate(&incoming).is_some_and(|item| item.pinned) {
            return Err("请先关闭置顶筛选");
        }
        self.insert_direct_in(incoming, query, category)
    }
    pub(super) fn insert_direct_in(
        &mut self,
        incoming: Item,
        query: &str,
        category: Category,
    ) -> Result<usize, &'static str> {
        self.store(
            incoming,
            |_| true,
            "面板已满，移除部分条目后请重新发送",
            Some((query, category)),
        )
    }
    fn store(
        &mut self,
        mut incoming: Item,
        kept: impl Fn(&Item) -> bool,
        full: &'static str,
        filter: Option<(&str, Category)>,
    ) -> Result<usize, &'static str> {
        self.collect_failures();
        // The same duplicate supplies both its pin and its recognition result.
        // Verify pixel equality only once, before mutating the history.
        let existing = self.duplicate(&incoming);
        if let Some((query, category)) = filter {
            let visible = existing.unwrap_or(&incoming);
            if !category.matches(visible) {
                return Err("与当前分类不符，切到「全部」后请重新发送");
            }
            let searchable = if matches!(visible.content, Content::Saved(_)) {
                &incoming
            } else {
                visible
            };
            if !searchable.matches(&mut Search::new(query)) {
                return Err("不符合当前搜索，清除搜索词后请重新发送");
            }
        }
        if let Some(id) = existing.map(|item| item.id) {
            let item = self.take(id).unwrap();
            self.place(item);
            return Ok(id);
        }
        // Check pinned capacity before evicting anything. A refused insertion
        // must not partially clear an existing session.
        let disk = self.disk.load(Ordering::Relaxed);
        if disk != usize::MAX && disk.saturating_add(incoming.cost) > self.storage.disk_mib << 20 {
            return Err("磁盘软上限已达到，请清理不需要的记录");
        }
        let image = incoming.thumbnail.is_some();
        let limit = if image { MAX_PIXELS } else { MAX_BYTES };
        let total_limit = self.storage.payload_mib << 20;
        let protected: usize = self.items.iter().filter(|v| kept(v)).map(|v| v.cost).sum();
        // Pending writes count against RAM until the original has reached the
        // archive. They must not be evicted merely to free transient RAM.
        let reserved: usize = self
            .items
            .iter()
            .filter(|v| {
                v.thumbnail.is_some() == image
                    && (kept(v) || matches!(v.content, Content::Archived(_) | Content::Saved(_)))
                    && v.resident()
            })
            .map(|v| v.cost)
            .sum();
        let max_items = (MAX_INDEX - self.isolated.len())
            .min(self.limits.ordinary + self.items.partition_point(|item| item.pinned));
        if self.next >= usize::MAX / 2
            || self.items.len() >= max_items && self.items.iter().all(&kept)
            || incoming.cost > limit.saturating_sub(reserved)
            || incoming.cost > total_limit.saturating_sub(protected)
        {
            return Err(full);
        }
        let mut resident: usize = self
            .items
            .iter()
            .filter(|v| v.thumbnail.is_some() == image && v.resident())
            .map(|v| v.cost)
            .sum();
        while resident + incoming.cost > limit {
            let Some(old) = self.items.iter().rev().find(|v| {
                !kept(v)
                    && v.thumbnail.is_some() == image
                    && !matches!(v.content, Content::Archived(_) | Content::Saved(_))
            }) else {
                break;
            };
            resident -= old.cost;
            self.remove(old.id);
        }
        while self.payload_bytes() + incoming.cost > total_limit {
            let old = self.items.iter().rev().find(|v| !kept(v)).unwrap().id;
            self.remove(old);
        }
        if self.items.len() >= max_items {
            self.remove(self.items.iter().rev().find(|v| !kept(v)).unwrap().id);
        }
        self.next += 1;
        let id = self.next;
        incoming.id = id;
        incoming.verified = None;
        self.place(incoming);
        Ok(id)
    }
}

#[test]
fn workflow_a_categories_count_query_matches_and_respect_existing_pins() {
    let mut history = History::default();
    let text = history.add("A😀 图片".into()).unwrap();
    history.add("无关".into()).unwrap();
    let file = || Item::new(Content::Files(vec!["Z:\\样本\\图片.png".into()])).unwrap();
    let files = history.insert(file()).unwrap();
    let pixels = Bitmap::from_session_pixels(1, 1, vec![0; 4]).unwrap();
    let picture = || Item::new(Content::Image(pixels.clone())).unwrap();
    let image = history.insert(picture()).unwrap();
    history.pin(files);
    let expected = [
        vec![files, image, text],
        vec![text],
        vec![], // The query has no matching links.
        vec![image],
        vec![files],
    ];
    for (index, expected) in expected.into_iter().enumerate() {
        let category = Category::shortcut(&(index + 1).to_string()).unwrap();
        let (rows, counts) = history.filter(" 图片 ", category);
        assert_eq!(rows, expected);
        assert_eq!(counts, [3, 1, 0, 1, 1]);
    }
    let pinned = history.filter_view("图片", Category::All, true, |_| false);
    assert_eq!(pinned, (vec![files], [1, 0, 0, 0, 1]));
    assert!(Category::shortcut("6").is_none());
    assert!(history.accepts(Category::Pinned, &file()));
    assert!(!history.accepts(Category::Image, &file()));
    assert_eq!(history.insert_direct(file(), "图片").unwrap(), files);
    history.pin(files);
    assert!(!history.accepts(Category::Pinned, &file()));
    let result: Arc<str> = "本地识别 Echo".into();
    assert!(history.remember_ocr(image, result.clone()));
    assert_eq!(history.filter("echo", Category::Image).0, [image]);
    assert!(history.filter("echo", Category::Text).0.is_empty());
    assert_eq!(history.insert_direct(picture(), "ECHO").unwrap(), image);
    assert!(Arc::ptr_eq(
        history.get(image).unwrap().ocr.as_ref().unwrap(),
        &result
    ));
    assert_eq!(history.len(), 4);
    history.remove(image);
    assert_eq!(Arc::strong_count(&result), 1);
    assert!(history.filtered("Echo").is_empty());
    assert!(history.filter("图片", Category::Pinned).0.is_empty());
    assert_eq!(history.filter("a😀", Category::All).0, [text]);
    assert_eq!(history.len(), 3);
    let link = history.add("https://example.org/图片".into()).unwrap();
    assert_eq!(history.filter("图片", Category::Link), (vec![link], [3, 1, 1, 0, 1]));
}

#[test]
fn session_pipe_direct_offers_preserve_search_and_existing_entries() {
    let mut history = History::default();
    let entry = |text: &str| Item::new(Content::Text(text.to_owned())).unwrap();
    let original = "  原文\r\nAbc😀 ";
    let id = history.insert_direct(entry(original), " ABC ").unwrap();
    assert_eq!(history.filtered("abc"), [id]);
    assert_eq!(
        history.get(id).unwrap().content,
        Content::Text(original.into())
    );
    assert!(history.insert_direct(entry("无关"), "abc").is_err());
    assert_eq!(history.len(), 1);
    for n in 1..MAX_ITEMS {
        history.add(n.to_string()).unwrap();
    }
    let before = history.filtered("");
    assert!(history.insert_direct(entry("超额"), "").is_err());
    assert_eq!(history.filtered(""), before);
    assert_eq!(history.insert_direct(entry(original), "").unwrap(), id);
    assert_eq!(history.len(), MAX_ITEMS);
    assert_eq!(history.filtered("")[0], id);
}

#[test]
fn media_clip_mixed_history_and_preview_pixels() {
    let mut bytes = vec![0; 40];
    bytes[0] = 40;
    bytes[4] = 2;
    bytes[8] = 1;
    bytes[12] = 1;
    bytes[14] = 32;
    bytes.extend([3, 2, 1, 0, 255, 13, 8, 0]);
    let photo = Content::Image(Bitmap::from_dib(&bytes).unwrap());
    let mut history = History::default();
    let add = |h: &mut History, value: Content| h.insert(Item::new(value).unwrap()).unwrap();
    let id = add(&mut history, photo.clone());
    let thumb = history.get(id).unwrap().thumbnail.as_ref().unwrap().clone();
    assert_eq!(
        thumb.as_bytes(0),
        Some(&[3, 2, 1, 255, 255, 13, 8, 255][..])
    );
    let files = add(
        &mut history,
        Content::Files(vec![
            "Z:\\样本\\README.MD".into(),
            "Z:\\样本\\备用.txt".into(),
        ]),
    );
    assert_eq!(history.filtered("readme"), [files]);
    assert_eq!(history.filtered("备用"), [files]);
    assert_eq!(history.filtered("图片"), [id]);
    assert_eq!(add(&mut history, photo), id);
    assert_eq!(history.pixels, 8);
    history.pin(files);
    for n in 0..MAX_ITEMS - 2 {
        history.add(n.to_string()).unwrap();
    }
    let receipt = history
        .insert_preserving(Item::new(Content::Text("识别".into())).unwrap(), Some(id))
        .unwrap();
    assert!(history.get(receipt).is_some() && history.get(id).is_some());
    history.clear_unpinned();
    assert_eq!(history.filtered(""), [files]);
    assert!(
        history.pixels == 0
            && history.retired.len() == 1
            && Arc::ptr_eq(&history.retired[0], &thumb)
    );
}

#[test]
fn session_preserves_pins_ids_and_original_content() {
    let mut data = History::default();
    let id = data.add("  中文\r\nOne😀 ".into()).unwrap();
    data.pin(id);
    for n in 0..MAX_ITEMS + 5 {
        data.add(n.to_string()).unwrap();
    }
    // Pinned records do not consume the ordinary history allowance.
    assert_eq!(data.len(), MAX_ITEMS + 1);
    assert_eq!(data.items.iter().filter(|item| !item.pinned).count(), MAX_ITEMS);
    assert_eq!(data.filtered("onE😀"), vec![id]);
    assert_eq!(data.add("  中文\r\nOne😀 ".into()).unwrap(), id);
    assert_eq!(data.filtered("")[0], id);
    data.clear_unpinned();
    assert_eq!(data.len(), 1);
    assert!(matches!(&data.get(id).unwrap().content,Content::Text(t) if t=="  中文\r\nOne😀 "));
    assert!(data.remove(id).is_some());
    assert!(data.get(id).is_none());
    assert_eq!(data.bytes, 0);
}

#[test]
fn focused_a_listener_eviction_keeps_the_selected_unpinned_row() {
    let mut data = History::default();
    let selected = data.add("selected".into()).unwrap();
    let oldest_other = data.add("older".into()).unwrap();
    for n in 2..MAX_ITEMS {
        data.add(n.to_string()).unwrap();
    }
    let mut collect = |s: &str| {
        data.insert_preserving(
            Item::new(Content::Text(s.to_owned())).unwrap(),
            Some(selected),
        )
        .unwrap()
    };
    let arrival = collect("new");
    assert_eq!(collect("new"), arrival);
    assert_eq!(data.len(), MAX_ITEMS);
    assert!(data.get(selected).is_some_and(|item| !item.pinned));
    assert!(data.get(oldest_other).is_none());
    assert!(data.get(arrival).is_some());
}

#[test]
fn pinned_capacity_rejects_without_partial_eviction() {
    let mut data = History::default();
    for i in 0..32 {
        let id = data.add(format!("{i:02}{}", "a".repeat(32765))).unwrap();
        data.pin(id);
    }
    let last = data.add("keep".into()).unwrap();
    assert!(data.add("b".repeat(64)).is_err());
    assert!(data.get(last).is_some());
    assert!(data.bytes <= MAX_BYTES);
}

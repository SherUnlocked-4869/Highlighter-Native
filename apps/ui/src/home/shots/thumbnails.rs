//! On entry, try the visible cards' HD cache before displaying a sidecar.
//! Scrolling defers HD work. Only settled viewports can start a PNG decode.
//! All paths, including hover crops, share one worker without a task queue.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(super) const HEIGHT: f32 = 158.;
pub(super) const GAP: f32 = 16.;
const CACHE_BYTES: usize = 16 * 1024 * 1024;
const CACHE_COUNT: usize = 48;
const MAX_VISIBLE: usize = CACHE_COUNT;
const _: () = assert!(280 * 160 * 4 * MAX_VISIBLE <= CACHE_BYTES);
const SETTLE: Duration = Duration::from_millis(140);
const BATCH_COUNT: usize = 6;
// Keep batch output no larger than the previous single largest HD tile.
const BATCH_BYTES: usize = 960 * 480 * 4;

pub(super) fn card_image((w, h, bytes): (u32, u32, Vec<u8>)) -> Option<image::RgbaImage> {
    // An overallocated file buffer can exceed the tile's share even when
    // every pixel fits. Release its spare capacity on the worker thread.
    image::RgbaImage::from_raw(w, h, bytes.into_boxed_slice().into_vec())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Target(u32, u32);

impl Target {
    fn card(width: f32, cols: usize, dpi: f32, visible: usize) -> Self {
        let inner = (width + GAP) / cols as f32 - GAP - 2.; // 1 px border on each side
        let w = (inner * dpi).ceil().clamp(1., 960.);
        let h = (HEIGHT * dpi).ceil().clamp(1., 480.);
        // If a very tall display exposes many rows, shrink the targets together.
        // A whole viewport must fit without evicting and rereading its own tiles.
        let budget = CACHE_BYTES / (4 * visible.max(1));
        let scale = (budget as f64 / f64::from(w * h)).sqrt().min(1.);
        Self(
            (w as f64 * scale).max(1.) as u32,
            (h as f64 * scale).max(1.) as u32,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Sidecar,
    CacheMiss(Target),
    // Also remember a failed upgrade so a malformed PNG won't loop on paint.
    Finished(Target),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    CacheFirst(Target),
    Sidecar,
    Generate(Target),
    Upgrade(Target),
}

impl Read {
    fn batch_size(self) -> usize {
        match self {
            Self::CacheFirst(Target(w, h)) => {
                let pixels = (w as usize * h as usize).max(280 * 160);
                (BATCH_BYTES / (pixels * 4)).clamp(1, BATCH_COUNT)
            }
            Self::Sidecar => BATCH_COUNT,
            Self::Generate(_) | Self::Upgrade(_) => 1,
        }
    }

    fn load(self, item: &Item, cancelled: &impl Fn() -> bool) -> (Stage, Option<image::RgbaImage>) {
        let (stage, pixels) = match self {
            Self::CacheFirst(t @ Target(w, h)) => {
                if let Some(pixels) = item.cached_thumbnail(w, h, cancelled) {
                    (Stage::Finished(t), Some(pixels))
                } else {
                    (
                        Stage::CacheMiss(t),
                        (!cancelled()).then(|| item.thumbnail()).flatten(),
                    )
                }
            }
            Self::Sidecar => (Stage::Sidecar, item.thumbnail()),
            Self::Generate(t @ Target(w, h)) => {
                (Stage::Finished(t), item.generate_thumbnail(w, h, cancelled))
            }
            Self::Upgrade(t @ Target(w, h)) => {
                (Stage::Finished(t), item.scaled_thumbnail(w, h, cancelled))
            }
        };
        (stage, pixels.and_then(card_image))
    }
}

struct Entry {
    token: u64,
    tile: Option<Tile>,
    bytes: usize,
    stage: Stage,
}

#[derive(Default)]
pub(super) struct Thumbnails {
    cache: VecDeque<Entry>,
    visible: Vec<(usize, u64)>,
    top: Option<gpui::ListOffset>,
    // A new Gallery owns one opening pass. pause() also runs on layout,
    // visibility and filter changes, so it must not rearm that pass.
    first_pass_done: bool,
    target: Target,
    settling: Option<gpui::Task<()>>,
    reading: Option<Arc<AtomicBool>>,
    pub(super) peek: Option<peek::Request>,
}

impl Thumbnails {
    fn entry(&self, token: u64) -> Option<&Entry> {
        self.cache.iter().find(|e| e.token == token)
    }

    pub(super) fn get(&self, token: u64) -> Option<&Option<Tile>> {
        let entry = self.entry(token)?;
        // If both files were absent, keep the empty card until the PNG
        // attempt finishes. Only a terminal failure needs the open hint.
        (entry.tile.is_some() || matches!(entry.stage, Stage::Finished(_))).then_some(&entry.tile)
    }

    pub(super) fn pause(&mut self) {
        self.visible.clear();
        self.settling = None;
        self.peek = None;
        if let Some(cancel) = &self.reading {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(u64) -> bool, cx: &mut App) {
        self.cache.retain_mut(|entry| {
            if keep(entry.token) {
                return true;
            }
            if let Some(t) = entry.tile.take() {
                cx.drop_image(t, None);
            }
            false
        });
    }

    pub(super) fn visible(&self, token: u64) -> bool {
        self.visible.iter().any(|&(_, id)| id == token)
    }

    fn eviction(&self) -> Option<usize> {
        if self.cache.len() <= CACHE_COUNT
            && self.cache.iter().map(|e| e.bytes).sum::<usize>() <= CACHE_BYTES
        {
            return None;
        }
        // In a much taller window some previous tiles may exceed their new
        // share. Drop those before their replacements to keep a hard bound.
        self.cache
            .iter()
            .position(|e| !self.visible(e.token))
            .or_else(|| {
                self.cache
                    .iter()
                    .position(|e| e.bytes > CACHE_BYTES / self.visible.len().max(1))
            })
    }

    fn set_top(&mut self, top: gpui::ListOffset) {
        if self.top.is_some_and(|old| old != top) {
            self.first_pass_done = true;
        }
        self.top = Some(top);
    }

    fn pending_upgrade(&self) -> Option<(usize, Read)> {
        self.visible.iter().find_map(|&(i, id)| {
            let stage = self.entry(id).map(|e| e.stage);
            match stage {
                Some(Stage::Finished(t)) if t == self.target => None,
                Some(Stage::CacheMiss(t)) if t == self.target => Some((i, Read::Generate(t))),
                _ => Some((i, Read::Upgrade(self.target))),
            }
        })
    }

    fn next(&mut self, settled: bool) -> Option<(Read, Vec<usize>)> {
        if self.visible.is_empty() {
            return None;
        }
        let read = if self.first_pass_done {
            Read::Sidecar
        } else {
            Read::CacheFirst(self.target)
        };
        let missing: Vec<_> = self
            .visible
            .iter()
            .filter(|&&(_, id)| self.entry(id).is_none())
            .take(read.batch_size())
            .map(|&(i, _)| i)
            .collect();
        if !missing.is_empty() {
            return Some((read, missing));
        }
        // A slow first batch must not let a cold PNG block later warm hits.
        if !settled && self.first_pass_done {
            return None;
        }
        self.first_pass_done = true;
        let Some((i, read)) = self.pending_upgrade() else {
            // A fully cached first screen needs no wakeup at 140 ms.
            self.settling = None;
            return None;
        };
        settled.then(|| (read, vec![i]))
    }

    fn accept(
        &mut self,
        id: u64,
        stage: Stage,
        data: Option<image::RgbaImage>,
        cx: &mut App,
    ) -> bool {
        if !self.visible(id)
            || matches!(stage, Stage::CacheMiss(t) | Stage::Finished(t) if t != self.target)
        {
            return false;
        }
        if let Some(entry) = self.cache.iter_mut().find(|e| e.token == id) {
            if !matches!(stage, Stage::Finished(_)) {
                return false;
            }
            if data.is_none() {
                let reveal_hint =
                    entry.tile.is_none() && !matches!(entry.stage, Stage::Finished(_));
                entry.stage = stage;
                return reveal_hint;
            }
        }
        self.retain(|token| token != id, cx);
        self.cache.push_back(Entry {
            token: id,
            bytes: data.as_ref().map_or(0, |img| img.as_raw().capacity()),
            tile: data.map(tile),
            stage,
        });
        while let Some(i) = self.eviction() {
            if let Some(t) = self.cache.remove(i).and_then(|e| e.tile) {
                cx.drop_image(t, None);
            }
        }
        true
    }
}

impl Gallery {
    pub(super) fn request_visible(&mut self, dpi: f32, cx: &mut Context<Self>) {
        if self.busy || self.departing.is_some() || self.preview.is_some() || self.rows.is_empty() {
            return;
        }
        let bounds = self.list.viewport_bounds();
        let top = self.list.logical_scroll_top();
        let mut visible = Vec::new();
        if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            for n in top.item_ix..self.list.item_count() {
                let Some(row) = self.list.bounds_for_item(n) else {
                    break;
                };
                if row.top() >= bounds.bottom() || visible.len() >= MAX_VISIBLE {
                    break;
                }
                if row.top() + px(HEIGHT + 1.) <= bounds.top() {
                    continue;
                }
                for &i in self
                    .shown()
                    .iter()
                    .skip(n * self.cols)
                    .take(self.cols.min(MAX_VISIBLE - visible.len()))
                {
                    visible.push((i, self.items[i].thumbnail_token()));
                }
            }
        }
        let target = Target::card(bounds.size.width.into(), self.cols, dpi, visible.len());
        let state = &mut self.thumbs;
        if visible.is_empty() {
            state.pause();
            return;
        }
        if state.visible == visible && state.top == Some(top) && state.target == target {
            self.read_thumbnails(cx);
            return;
        }
        state.pause();
        state.set_top(top);
        state.visible = visible;
        state.target = target;
        // A scroll within an already upgraded viewport needs no timer or I/O.
        if state.pending_upgrade().is_none() {
            return;
        }
        state.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                this.thumbs.settling = None;
                this.read_thumbnails(cx);
            });
        }));
        self.read_thumbnails(cx);
    }

    pub(super) fn read_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.thumbs.reading.is_some() || self.busy || self.preview.is_some() {
            return;
        }
        if let Some(peek) = self.thumbs.peek.take()
            && !peek.cancel.load(Ordering::Relaxed)
        {
            self.thumbs.reading = Some(peek.cancel.clone());
            cx.spawn(async move |this, cx| {
                let cancel = peek.cancel;
                let output = peek.output;
                let rect = peek.rect;
                let item = peek.item;
                let stop = cancel.clone();
                let data = cx
                    .background_spawn(async move {
                        let [x, y, w, h] = rect;
                        let bytes =
                            item.preview_region(x, y, w, h, || stop.load(Ordering::Relaxed))?;
                        image::RgbaImage::from_raw(w, h, bytes)
                    })
                    .await;
                if let Some(data) = data
                    && !cancel.load(Ordering::Relaxed)
                {
                    let _ = output.update(cx, |peek, cx| {
                        peek.image = Some(tile(data));
                        cx.notify();
                    });
                }
                let _ = this.update(cx, |this, cx| {
                    this.thumbs.reading = None;
                    this.read_thumbnails(cx);
                });
            })
            .detach();
            return;
        }
        let settled = self.thumbs.settling.is_none();
        let Some((read, indices)) = self.thumbs.next(settled) else {
            return;
        };
        let items: Vec<_> = indices.into_iter().map(|i| self.items[i].clone()).collect();
        let cancel = Arc::new(AtomicBool::new(false));
        self.thumbs.reading = Some(cancel.clone());
        cx.spawn(async move |this, cx| {
            let flag = cancel.clone();
            let images = cx
                .background_spawn(async move {
                    let cancelled = || flag.load(Ordering::Relaxed);
                    items
                        .into_iter()
                        .take_while(|_| !cancelled())
                        .map(|item| {
                            let (stage, image) = read.load(&item, &cancelled);
                            (item.thumbnail_token(), stage, image)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.thumbs.reading = None;
                // Discard the whole cancelled batch, including fallback images.
                // A stale placeholder must not replace a newer cache hit.
                if !cancel.load(Ordering::Relaxed) {
                    let mut changed = false;
                    for (id, stage, image) in images {
                        changed |= this.thumbs.accept(id, stage, image, cx);
                    }
                    if changed {
                        cx.notify();
                    }
                }
                this.read_thumbnails(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(token: u64, bytes: usize, tried: Option<Target>) -> Entry {
        Entry {
            token,
            bytes,
            stage: tried.map_or(Stage::Sidecar, Stage::Finished),
            tile: None,
        }
    }

    #[test]
    fn card_target_matches_physical_box_and_fits_whole_viewport() {
        for (dpi, w, h) in [
            (1., 300, 158),
            (1.25, 375, 198),
            (1.5, 450, 237),
            (2., 600, 316),
        ] {
            assert_eq!(Target::card(938., 3, dpi, 9), Target(w, h));
        }
        for n in 1..=MAX_VISIBLE {
            let Target(w, h) = Target::card(988., 2, 4., n);
            assert!(w <= 960 && h <= 480);
            assert!(w as usize * h as usize * 4 * n <= CACHE_BYTES);
        }
    }

    #[test]
    fn first_visible_pass_reads_hd_before_settling_and_skips_all_work_on_hits() {
        let mut s = Thumbnails::default();
        assert_eq!(s.next(true), None); // no measured rows yet
        let target = Target(450, 237);
        s.target = target;
        s.set_top(Default::default());
        s.visible = (0..9).map(|i| (i, i as u64)).collect();
        for range in [0..4, 4..8, 8..9] {
            assert_eq!(
                s.next(false),
                Some((Read::CacheFirst(target), range.clone().collect()))
            );
            s.cache
                .extend(range.map(|i| entry(i as u64, 0, Some(target))));
        }
        assert_eq!(s.next(false), None);
        assert_eq!(s.next(true), None);
        assert_eq!(s.pending_upgrade(), None);
        s.pause();
        s.visible = vec![(0, 8)];
        assert_eq!(s.next(false), None);
        s.visible.push((1, 12));
        assert_eq!(s.next(false), Some((Read::Sidecar, vec![1])));
    }

    #[test]
    fn a_cache_miss_waits_for_other_hits_and_generates_only_after_settle() {
        let target = Target(960, 480);
        let mut s = Thumbnails {
            target,
            visible: vec![(0, 41), (1, 42)],
            ..Default::default()
        };
        assert_eq!(s.next(false), Some((Read::CacheFirst(target), vec![0])));
        let mut miss = entry(41, 0, None);
        miss.stage = Stage::CacheMiss(target);
        s.cache.push_back(miss);
        // Even when the timer has elapsed, finish looking up the whole viewport.
        assert_eq!(s.next(true), Some((Read::CacheFirst(target), vec![1])));
        s.cache.push_back(entry(42, 0, Some(target)));
        assert_eq!(s.next(false), None);
        assert_eq!(s.next(true), Some((Read::Generate(target), vec![0])));
        s.cache[0].stage = Stage::Finished(target);
        assert_eq!(s.next(true), None);
        s.cache[0].stage = Stage::CacheMiss(target);
        s.target = Target(450, 237);
        assert_eq!(s.next(false), None);
        assert_eq!(s.next(true), Some((Read::Upgrade(s.target), vec![0])));
    }

    #[test]
    fn scroll_cancels_first_pass_and_keeps_the_existing_sidecar_delay() {
        let mut s = Thumbnails {
            visible: (0..9).map(|i| (i, i as u64)).collect(),
            target: Target(350, 198),
            ..Default::default()
        };
        s.set_top(Default::default());
        assert_eq!(
            s.next(false),
            Some((Read::CacheFirst(s.target), (0..6).collect()))
        );
        let stop = Arc::new(AtomicBool::new(false));
        s.reading = Some(stop.clone());
        s.pause();
        assert!(stop.load(Ordering::Relaxed));
        s.set_top(gpui::ListOffset {
            item_ix: 1,
            ..Default::default()
        });
        s.visible = (3..12).map(|i| (i, i as u64)).collect();
        assert_eq!(s.next(false), Some((Read::Sidecar, (3..9).collect())));
        s.cache = (3..12).map(|id| entry(id, 0, None)).collect();
        assert_eq!(s.next(false), None);
        assert_eq!(s.next(true), Some((Read::Upgrade(s.target), vec![3])));
        for entry in &mut s.cache {
            entry.stage = Stage::Finished(s.target);
        }
        assert_eq!(s.next(true), None);
        s.target = Target(420, 237);
        s.visible = vec![(3, 3)];
        assert_eq!(s.next(true), Some((Read::Upgrade(s.target), vec![3])));
        s.visible = vec![(3, 101)]; // revision changed in the same slot
        assert_eq!(s.next(false), Some((Read::Sidecar, vec![3])));
    }

    #[test]
    fn missing_both_files_is_pending_until_generation_finishes() {
        let target = Target(300, 158);
        let mut s = Thumbnails {
            target,
            visible: vec![(0, 9)],
            cache: [entry(9, 0, None)].into(),
            ..Default::default()
        };
        s.cache[0].stage = Stage::CacheMiss(target);
        assert!(s.get(9).is_none());
        assert_eq!(s.next(false), None);
        assert_eq!(s.next(true), Some((Read::Generate(target), vec![0])));
        s.cache[0].stage = Stage::Finished(target);
        assert!(matches!(s.get(9), Some(None)));
        assert_eq!(s.next(true), None);
    }

    #[test]
    fn first_batch_including_fallbacks_never_exceeds_one_maximum_tile() {
        for n in 1..=MAX_VISIBLE {
            for dpi in [0.75, 1., 1.25, 1.5, 2., 4.] {
                let target @ Target(w, h) = Target::card(938., 3, dpi, n);
                let count = Read::CacheFirst(target).batch_size();
                assert!((1..=BATCH_COUNT).contains(&count));
                assert!(count * (w as usize * h as usize).max(280 * 160) * 4 <= BATCH_BYTES);
            }
        }
        assert_eq!(Read::CacheFirst(Target(960, 480)).batch_size(), 1);
    }

    #[test]
    fn spare_file_capacity_cannot_evict_a_fully_visible_viewport() {
        let target = Target::card(988., 2, 4., MAX_VISIBLE);
        let mut pixels = Vec::with_capacity(CACHE_BYTES / MAX_VISIBLE + 4096);
        pixels.resize((target.0 * target.1 * 4) as usize, 0);
        let image = card_image((target.0, target.1, pixels)).unwrap();
        let bytes = image.as_raw().capacity();
        assert_eq!(bytes, image.as_raw().len());
        let state = Thumbnails {
            target,
            visible: (0..MAX_VISIBLE).map(|i| (i, i as u64)).collect(),
            cache: (0..MAX_VISIBLE)
                .map(|i| entry(i as u64, bytes, Some(target)))
                .collect(),
            ..Default::default()
        };
        assert_eq!(state.eviction(), None);
        assert_eq!(state.pending_upgrade(), None);
    }

    #[test]
    fn leaving_or_scrolling_cancels_the_single_worker() {
        let flag = Arc::new(AtomicBool::new(false));
        let mut state = Thumbnails {
            reading: Some(flag.clone()),
            visible: vec![(0, 42)],
            ..Default::default()
        };
        state.pause();
        assert!(flag.load(Ordering::Relaxed));
        assert!(state.reading.is_some());
        assert_eq!(state.next(true), None);
    }

    #[test]
    fn byte_and_count_eviction_keep_visible_tiles() {
        let mut s = Thumbnails {
            visible: vec![(0, 1)],
            ..Default::default()
        };
        s.cache.push_back(entry(1, 512, None));
        s.cache.push_back(entry(2, CACHE_BYTES, None));
        assert_eq!(s.eviction(), Some(1));
        s.cache.pop_back();
        for i in 2..=CACHE_COUNT {
            s.cache.push_back(entry(i as u64, 8, None));
        }
        assert_eq!(s.eviction(), None);
        s.cache.push_back(entry(99, 0, None));
        assert_eq!(s.eviction(), Some(1));
        s.visible = (0..MAX_VISIBLE).map(|i| (i, i as u64)).collect();
        s.cache = (0..MAX_VISIBLE)
            .map(|i| entry(i as u64, 960 * 480 * 4, None))
            .collect();
        while let Some(i) = s.eviction() {
            s.cache.remove(i);
        }
        assert!(s.cache.iter().map(|e| e.bytes).sum::<usize>() <= CACHE_BYTES);
    }
}

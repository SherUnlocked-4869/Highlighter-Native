//! Only settled, visible cards can read the HD cache or decode a missing tile.
//! Sidecars, HD tiles and hover crops share one worker without a work queue.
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

fn card_image((w, h, bytes): (u32, u32, Vec<u8>)) -> Option<image::RgbaImage> {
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

struct Entry {
    token: u64,
    tile: Option<Tile>,
    bytes: usize,
    // Remember a failed upgrade too. Keep the sidecar without retrying a
    // malformed image on every paint.
    tried: Option<Target>,
}

#[derive(Default)]
pub(super) struct Thumbnails {
    cache: VecDeque<Entry>,
    visible: Vec<(usize, u64)>,
    top: gpui::ListOffset,
    target: Target,
    settling: Option<gpui::Task<()>>,
    reading: Option<Arc<AtomicBool>>,
    pub(super) peek: Option<peek::Request>,
}

impl Thumbnails {
    pub(super) fn get(&self, token: u64) -> Option<&Option<Tile>> {
        self.cache
            .iter()
            .find(|e| e.token == token)
            .map(|e| &e.tile)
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

    fn pending_upgrade(&self) -> Option<usize> {
        self.visible.iter().find_map(|&(i, id)| {
            let tried = self
                .cache
                .iter()
                .find(|e| e.token == id)
                .and_then(|e| e.tried);
            (tried != Some(self.target)).then_some(i)
        })
    }

    fn next(&self) -> (Option<Target>, Vec<usize>) {
        let missing: Vec<_> = self
            .visible
            .iter()
            .filter(|&&(_, id)| self.get(id).is_none())
            .take(6)
            .map(|&(i, _)| i)
            .collect();
        if !missing.is_empty() || self.settling.is_some() {
            return (None, missing);
        }
        (
            Some(self.target),
            self.pending_upgrade().into_iter().collect(),
        )
    }

    fn accept(
        &mut self,
        id: u64,
        target: Option<Target>,
        data: Option<image::RgbaImage>,
        cx: &mut App,
    ) -> bool {
        if !self.visible(id) || target.is_some_and(|t| t != self.target) {
            return false;
        }
        if let Some(entry) = self.cache.iter_mut().find(|e| e.token == id) {
            if target.is_none() {
                return false;
            }
            if data.is_none() {
                entry.tried = target;
                return false;
            }
        }
        self.retain(|token| token != id, cx);
        self.cache.push_back(Entry {
            token: id,
            bytes: data.as_ref().map_or(0, |img| img.as_raw().capacity()),
            tile: data.map(tile),
            tried: target,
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
        if state.visible == visible && state.top == top && state.target == target {
            self.read_thumbnails(cx);
            return;
        }
        state.pause();
        state.top = top;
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
        let (target, indices) = self.thumbs.next();
        if indices.is_empty() {
            return;
        }
        let items: Vec<_> = indices.into_iter().map(|i| self.items[i].clone()).collect();
        let cancel = Arc::new(AtomicBool::new(false));
        self.thumbs.reading = Some(cancel.clone());
        cx.spawn(async move |this, cx| {
            let flag = cancel.clone();
            let images = cx
                .background_spawn(async move {
                    items
                        .into_iter()
                        .take_while(|_| !flag.load(Ordering::Relaxed))
                        .map(|item| {
                            let pixels = match target {
                                None => item.thumbnail(),
                                Some(Target(w, h)) => {
                                    item.scaled_thumbnail(w, h, || flag.load(Ordering::Relaxed))
                                }
                            };
                            let image = pixels.and_then(card_image);
                            (item.thumbnail_token(), image)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.thumbs.reading = None;
                // Sidecars are reusable across scale changes. A cancelled read
                // must never mark the new target as attempted.
                if target.is_none() || !cancel.load(Ordering::Relaxed) {
                    let mut changed = false;
                    for (id, image) in images {
                        changed |= this.thumbs.accept(id, target, image, cx);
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
            tried,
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
    fn missing_sidecars_before_one_visible_upgrade_and_no_retries() {
        let mut s = Thumbnails {
            visible: (0..9).map(|i| (i, i as u64)).collect(),
            target: Target(350, 198),
            ..Default::default()
        };
        assert_eq!(s.next(), (None, (0..6).collect()));
        s.cache = (0..9).map(|id| entry(id, 0, None)).collect();
        assert_eq!(s.next(), (Some(s.target), vec![0]));
        for entry in &mut s.cache {
            entry.tried = Some(s.target);
        }
        assert!(s.next().1.is_empty());
        s.target = Target(420, 237);
        s.visible = vec![(3, 3)];
        assert_eq!(s.next(), (Some(s.target), vec![3]));
        s.visible = vec![(3, 101)]; // revision changed in the same slot
        assert_eq!(s.next(), (None, vec![3]));
    }

    #[test]
    fn cached_tokens_survive_viewport_changes_but_replacements_start_with_sidecars() {
        let target = Target(450, 237);
        let mut s = Thumbnails {
            target,
            visible: vec![(0, 41), (1, 42)],
            cache: [entry(41, 2048, Some(target)), entry(42, 2048, Some(target))].into(),
            ..Default::default()
        };
        s.pause();
        s.visible = vec![(0, 42)];
        assert_eq!(s.pending_upgrade(), None);
        assert!(s.next().1.is_empty());
        s.visible.push((1, 43));
        assert_eq!(s.pending_upgrade(), Some(1));
        assert_eq!(s.next(), (None, vec![1]));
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
        assert!(state.next().1.is_empty());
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

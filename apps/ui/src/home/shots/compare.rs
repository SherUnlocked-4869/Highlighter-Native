//! Two explicit revisions, no background capture or access to editable layers.
use super::*;
use gpui::{CursorStyle, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent};
use platform_win::tr_format;
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
mod geometry;
use geometry::{Crop, Metrics, View};
mod difference;
mod panel;

const STALE: &str = "对比图片已变更或无法读取，请重新选择";
type Cancel = Arc<AtomicBool>;
fn cancel(token: &mut Option<Cancel>) {
    if let Some(stop) = token.take() {
        stop.store(true, Ordering::Relaxed);
    }
}

struct Photo {
    source: Arc<gallery::ComparisonImage>,
    image: Tile,
    visible: Option<(Crop, Tile)>,
    request: Option<Crop>,
    reading: Option<Cancel>,
    metrics: Rc<Cell<Metrics>>,
}

impl Photo {
    fn load(mut source: gallery::ComparisonImage) -> Option<Self> {
        let (w, h) = source.overview;
        let data = image::RgbaImage::from_raw(w, h, std::mem::take(&mut source.pixels))?;
        Some(Self {
            source: Arc::new(source),
            image: tile(data),
            visible: None,
            request: None,
            reading: None,
            metrics: Default::default(),
        })
    }
    fn size(&self) -> (u32, u32) {
        (self.source.item.width, self.source.item.height)
    }
    fn release(self, cx: &mut App) {
        let mut this = self;
        cancel(&mut this.reading);
        cx.drop_image(this.image, None);
        if let Some((_, detail)) = this.visible {
            cx.drop_image(detail, None);
        }
    }
}

pub(super) struct Pair {
    docs: [Item; 2],
    versions: [usize; 2],
    photos: Option<[Photo; 2]>,
    opening: Option<Cancel>,
    view: View,
    drag: Option<(Point<Pixels>, Metrics)>,
    differences: difference::State,
    overlay: bool,
    mouse: bool,
    space: bool,
}

impl Pair {
    fn same_size(&self) -> bool {
        self.photos
            .as_ref()
            .is_some_and(|[a, b]| a.size() == b.size())
    }
    fn shown(&self) -> usize {
        usize::from(self.overlay && (self.mouse || self.space))
    }
    fn release(&mut self, cx: &mut App) {
        cancel(&mut self.opening);
        self.clear_differences();
        if let Some(photos) = self.photos.take() {
            for photo in photos {
                photo.release(cx);
            }
        }
        self.reset_input();
    }
    fn reset_input(&mut self) {
        self.mouse = false;
        self.space = false;
        self.drag = None;
    }
}

impl Gallery {
    pub(super) fn compare(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.loading
            || self.departing.is_some()
            || self.preview.is_some()
            || self.comparison.is_some()
        {
            return;
        }
        let Ok(docs): Result<[Item; 2], _> = self.picked().try_into() else {
            return;
        };
        let versions = docs.each_ref().map(|item| item.version_count() - 1);
        self.comparison = Some(Pair {
            docs,
            versions,
            photos: None,
            opening: None,
            view: Default::default(),
            drag: None,
            differences: Default::default(),
            overlay: false,
            mouse: false,
            space: false,
        });
        self.thumbs.pause();
        self.filters.close();
        self.message.clear();
        w.focus(&self.focus, cx);
        self.compare_load(cx);
    }

    pub(super) fn release_comparison(&mut self, cx: &mut App) {
        if let Some(mut pair) = self.comparison.take() {
            pair.release(cx);
        }
    }
    pub(super) fn compare_blur(&mut self, cx: &mut Context<Self>) {
        if let Some(pair) = &mut self.comparison {
            pair.reset_input();
            cx.notify();
        }
    }
    fn compare_error(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        self.release_comparison(cx);
        self.selected.clear();
        self.message = reason.into();
        self.refresh_pending = true;
        cx.notify();
    }
    fn compare_version(&mut self, side: usize, step: isize, cx: &mut Context<Self>) {
        let Some(pair) = &mut self.comparison else {
            return;
        };
        if pair.opening.is_some() {
            return;
        }
        let Some(index) = pair.versions[side].checked_add_signed(step) else {
            return;
        };
        if index >= pair.docs[side].version_count() {
            return;
        }
        pair.versions[side] = index;
        self.compare_load(cx);
    }
    fn compare_load(&mut self, cx: &mut Context<Self>) {
        let Some(pair) = &mut self.comparison else {
            return;
        };
        pair.release(cx);
        let flag = Arc::new(AtomicBool::new(false));
        pair.opening = Some(flag.clone());
        let docs = pair.docs.clone();
        let indices = pair.versions;
        cx.spawn(async move |this, cx| {
            let stop = flag.clone();
            let result = cx
                .background_spawn(async move {
                    let read = |i: usize| {
                        docs[i].comparison_image(indices[i], || stop.load(Ordering::Relaxed))
                    };
                    Ok::<_, &'static str>([read(0)?, read(1)?])
                })
                .await;
            let _ = this.update(cx, |gallery, cx| {
                let Some(pair) = &mut gallery.comparison else {
                    return;
                };
                if !pair
                    .opening
                    .as_ref()
                    .is_some_and(|key| Arc::ptr_eq(&flag, key))
                {
                    return;
                }
                pair.opening = None;
                match result {
                    Ok([a, b]) => {
                        let (Some(a), Some(b)) = (Photo::load(a), Photo::load(b)) else {
                            gallery.compare_error(STALE, cx);
                            return;
                        };
                        pair.photos = Some([a, b]);
                        pair.overlay &= pair.same_size();
                        cx.notify();
                    }
                    Err(reason) => gallery.compare_error(reason, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    // Paint a bounded overview immediately. Wait for motion to settle before
    // decoding one native-resolution rectangle per side, never a full long PNG.
    fn compare_detail(
        &mut self,
        side: usize,
        identity: gpui::ImageId,
        request: Option<Crop>,
        cx: &mut Context<Self>,
    ) {
        let Some(photo) = self
            .comparison
            .as_mut()
            .and_then(|p| p.photos.as_mut())
            .map(|v| &mut v[side])
        else {
            return;
        };
        if photo.image.id != identity || photo.request == request {
            return;
        }
        cancel(&mut photo.reading);
        photo.request = request;
        let Some(area @ Crop(x, y, w, h)) = request else {
            if let Some((_, old)) = photo.visible.take() {
                cx.drop_image(old, None);
                cx.notify();
            }
            return;
        };
        if photo
            .visible
            .as_ref()
            .is_some_and(|(shown, _)| shown.contains(area))
        {
            return;
        }
        let item = photo.source.item.clone();
        let token = Arc::new(AtomicBool::new(false));
        photo.reading = Some(token.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            if token.load(Ordering::Relaxed) {
                return;
            }
            let stop = token.clone();
            let data = cx
                .background_spawn(async move {
                    let pixels =
                        item.preview_region(x, y, w, h, || stop.load(Ordering::Relaxed))?;
                    image::RgbaImage::from_raw(w, h, pixels)
                })
                .await;
            if token.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |gallery, cx| {
                let Some(photo) = gallery
                    .comparison
                    .as_mut()
                    .and_then(|p| p.photos.as_mut())
                    .map(|p| &mut p[side])
                else {
                    return;
                };
                if photo.image.id != identity
                    || !photo
                        .reading
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                photo.reading = None;
                let Some(data) = data else {
                    gallery.compare_error(STALE, cx);
                    return;
                };
                if let Some((_, old)) = photo.visible.replace((area, tile(data))) {
                    cx.drop_image(old, None);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

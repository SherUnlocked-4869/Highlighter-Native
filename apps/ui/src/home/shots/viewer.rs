//! Zoom is measured in physical pixels. Oversized captures keep an overview and
//! one native-resolution region, regardless of the length of the original.
use super::*;
use gpui::{Pixels, Size, point};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn oversized(w: u32, h: u32) -> bool {
    w.max(h) > Item::PREVIEW_REGION_EDGE || w.saturating_mul(h) > Item::PREVIEW_REGION_PIXELS
}

// Keep resize headroom without allocating a 12 MP overview in a small window.
pub(super) fn overview_edge(viewport: Size<Pixels>, dpi: f32) -> u32 {
    let edge = f32::from(viewport.width.max(viewport.height)) * dpi;
    (edge.ceil() as u32).clamp(2048, 4096)
}

pub(super) struct Layout {
    pub size: Size<Pixels>,
    pub limit: Size<Pixels>,
    pub scale: f32,
}

impl Layout {
    pub(super) fn percent(&self) -> String {
        let percent = self.scale * 100.;
        // Avoid reporting 100% for a slightly reduced fit, or 0% for a long strip.
        if percent < 0.01 {
            "<0.01".into()
        } else if percent < 1. {
            format!("{percent:.2}")
        } else if (99.5..100.).contains(&percent) {
            format!("{:.1}", (percent * 10.).floor() / 10.)
        } else {
            format!("{percent:.0}")
        }
    }
}

pub(super) fn layout(
    source: (u32, u32),
    overview: (u32, u32),
    viewport: Size<Pixels>,
    dpi: f32,
    zoom: bool,
) -> Layout {
    let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let scale = if zoom {
        1.
    } else {
        ((w - 96.).max(1.) * dpi / sw)
            .min((h - 154.).max(1.) * dpi / sh)
            .min(overview.0.max(overview.1) as f32 / sw.max(sh))
    };
    // Even on an 8K desktop the scroll port must fit one bounded request.
    // Reserve two physical pixels for fractional-DPI rounding at its edges.
    let cap = (Item::PREVIEW_REGION_EDGE as f32 / w.max(h))
        .min((Item::PREVIEW_REGION_PIXELS as f32 / (w * h)).sqrt())
        .min(dpi);
    let limit = |n: f32| px(((n * cap).floor() - 2.).max(1.) / dpi);
    let displayed = |n: f32| px((n * scale).round().max(1.) / dpi);
    Layout {
        size: size(displayed(sw), displayed(sh)),
        limit: size(limit(w), limit(h)),
        scale,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Region {
    fn covers(self, v: Self) -> bool {
        self.x <= v.x
            && self.y <= v.y
            && self.x + self.w >= v.x + v.w
            && self.y + self.h >= v.y + v.h
    }

    fn padded(self, (width, height): (u32, u32)) -> Self {
        let x = self.x.saturating_sub(96);
        let y = self.y.saturating_sub(96);
        let w = (self.x + self.w + 96).min(width) - x;
        let h = (self.y + self.h + 96).min(height) - y;
        if oversized(w, h) {
            self
        } else {
            Self { x, y, w, h }
        }
    }

    fn visible(
        canvas: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        dpi: f32,
        (width, height): (u32, u32),
    ) -> Option<Self> {
        let area = canvas.intersect(&clip);
        let device = |v: Pixels| (f32::from(v) * dpi).round() as u32;
        let x = device(area.left() - canvas.left()).min(width);
        let y = device(area.top() - canvas.top()).min(height);
        let w = device(area.size.width).min(width - x);
        let h = device(area.size.height).min(height - y);
        (w > 0 && h > 0).then_some(Self { x, y, w, h })
    }
}

#[derive(Default)]
pub(super) struct Viewer {
    pub opening: Option<Arc<AtomicBool>>,
    queued: Option<(String, u64)>,
    active: Option<Arc<AtomicBool>>,
    target: Option<Region>,
    shown: Option<(Region, Tile)>,
    failed: bool,
}

impl Viewer {
    pub(super) fn cancel_open(&mut self) {
        self.queued = None;
        if let Some(stop) = &self.opening {
            stop.store(true, Ordering::Relaxed);
        }
    }

    // The worker still owns the single decode slot until its reply arrives.
    pub(super) fn queue(&mut self, id: &str, token: u64) {
        if self
            .opening
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
        {
            self.queued = Some((id.to_owned(), token));
        }
    }

    pub(super) fn finish_open(&mut self) -> Option<(String, u64)> {
        self.opening = None;
        self.queued.take()
    }

    pub(super) fn begin(&mut self) -> Arc<AtomicBool> {
        self.cancel_region();
        let stop = Arc::new(AtomicBool::new(false));
        self.opening = Some(stop.clone());
        stop
    }

    fn cancel_region(&self) {
        // Don't free the slot until the worker has acknowledged cancellation.
        if let Some(stop) = &self.active {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn reset(&mut self, w: Option<&mut Window>, cx: &mut App) {
        self.cancel_region();
        self.failed = false;
        self.target = None;
        if let Some((_, image)) = self.shown.take() {
            cx.drop_image(image, w);
        }
    }

    pub(super) fn status(&self) -> &'static str {
        use platform_win::locale::pick;
        if self.failed {
            pick(
                " · 原图读取失败，显示缩小预览",
                " · Original unavailable, reduced preview",
                " · 原圖讀取失敗，顯示縮小預覽",
            )
        } else if self.shown.is_none() || self.target.is_some() {
            pick(
                " · 正在载入原图…",
                " · Loading original…",
                " · 正在載入原圖…",
            )
        } else {
            ""
        }
    }

    pub(super) fn overlay(&self, p: &Preview, cx: &Context<Gallery>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let id = p.image.id;
        let source = (p.item.width, p.item.height);
        let shown = self.shown.clone();
        let current = shown.as_ref().map(|(area, _)| *area);
        let target = self.target;
        // Prepaint sees the final scroll offset, clipping and monitor DPI.
        // Only a changed region schedules work, with no idle frame callbacks.
        gpui::canvas(
            move |bounds, w, cx| {
                let clip = w.content_mask().bounds;
                let Some(v) = Region::visible(bounds, clip, w.scale_factor(), source) else {
                    return;
                };
                let next = if current.is_some_and(|area| area.covers(v)) {
                    None
                } else if target.is_some_and(|area| area.covers(v)) {
                    return;
                } else {
                    Some(v.padded(source))
                };
                if next != target {
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if !this
                                .preview
                                .as_ref()
                                .is_some_and(|p| p.image.id == id && p.zoom)
                            {
                                return;
                            }
                            this.viewer.cancel_region();
                            this.viewer.failed = false;
                            this.viewer.target = next;
                            this.load_region(cx);
                            cx.notify();
                        });
                    });
                }
            },
            move |bounds, _, w, _| {
                let Some((region, image)) = shown else { return };
                let logical = |n: u32| px(n as f32 / w.scale_factor());
                let dest = Bounds::new(
                    bounds.origin + point(logical(region.x), logical(region.y)),
                    size(logical(region.w), logical(region.h)),
                );
                let _ = w.paint_image(dest, dest, Default::default(), image, 0, false);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Gallery {
    pub(super) fn clear_preview(&mut self, mut w: Option<&mut Window>, cx: &mut App) {
        self.viewer.cancel_open();
        self.viewer.reset(w.as_deref_mut(), cx);
        self.release_tone(w.as_deref_mut(), cx);
        if let Some(p) = self.preview.take() {
            cx.drop_image(p.image, w);
        }
    }

    pub(super) fn toggle_zoom(
        &mut self,
        pos: gpui::Point<Pixels>,
        image: Size<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.preview else { return };
        if self.busy {
            return;
        }
        self.message.clear();
        p.zoom = !p.zoom;
        if !p.zoom {
            self.viewer.reset(Some(w), cx);
            p.scroll.set_offset(Default::default());
        } else {
            // Center the clicked part of a long capture instead of jumping to its top.
            let area = p.scroll.bounds();
            let delta = pos - area.center();
            let offset = |at: Pixels, extent: Pixels, view: Pixels, pixels: u32| {
                view / 2. - px((0.5 + at / extent) * pixels as f32 / w.scale_factor())
            };
            p.scroll.set_offset(point(
                offset(delta.x, image.width, area.size.width, p.item.width),
                offset(delta.y, image.height, area.size.height, p.item.height),
            ));
        }
        cx.notify();
    }

    pub(super) fn load_region(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(region)) = (&self.preview, self.viewer.target) else {
            return;
        };
        if !p.zoom || self.busy || self.viewer.active.is_some() || self.viewer.failed {
            return;
        }
        let item = p.item.clone();
        let stop = Arc::new(AtomicBool::new(false));
        self.viewer.active = Some(stop.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(60))
                .await;
            let cancel = stop.clone();
            let data = cx
                .background_spawn(async move {
                    let cancelled = || cancel.load(Ordering::Relaxed);
                    if cancelled() {
                        return None;
                    }
                    let Region { x, y, w, h } = region;
                    let data = item.preview_region(x, y, w, h, cancelled)?;
                    image::RgbaImage::from_raw(w, h, data)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.viewer.active = None;
                if stop.load(Ordering::Relaxed) || this.viewer.target != Some(region) {
                    this.load_region(cx);
                    return;
                }
                if let Some(data) = data {
                    this.viewer.target = None;
                    if let Some((_, old)) = this.viewer.shown.replace((region, tile(data))) {
                        cx.drop_image(old, None);
                    }
                } else {
                    // Remember this failed area until a new request or zoom change.
                    this.viewer.failed = true;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_zoom_and_small_images_follow_monitor_dpi() {
        let viewport = size(px(1024.), px(730.));
        for dpi in [1., 1.25, 1.5, 1.75, 2.] {
            for (source, overview) in [
                ((641, 333), (641, 333)),
                ((3840, 2160), (3840, 2160)),
                ((1080, 20000), (221, 4096)),
            ] {
                let zoom = layout(source, overview, viewport, dpi, true);
                assert_eq!(zoom.scale, 1.);
                assert_eq!(zoom.percent(), "100");
                assert_eq!((f32::from(zoom.size.width) * dpi).round() as u32, source.0);
                assert_eq!((f32::from(zoom.size.height) * dpi).round() as u32, source.1);
            }
            let fit = layout((641, 333), (641, 333), viewport, dpi, false);
            assert_eq!(fit.scale, 1.);
        }
    }

    #[test]
    fn fit_uses_original_aspect_and_percentage_even_for_reduced_overview() {
        let viewport = size(px(1096.), px(654.));
        let long = layout((2000, 16000), (512, 4096), viewport, 2., false);
        assert_eq!(long.scale, 0.0625);
        assert_eq!(long.size, size(px(62.5), px(500.)));
        let wide = layout((16000, 2000), (4096, 512), viewport, 2., false);
        assert_eq!(wide.scale, 0.125);
        assert_eq!(wide.size, size(px(1000.), px(125.)));
        let almost = layout((1002, 500), (1002, 500), viewport, 1., false);
        assert_ne!(almost.percent(), "100");
        let narrow = layout((400, 100000), (16, 4096), viewport, 1., false);
        assert_eq!(narrow.percent(), "0.50");
    }

    #[test]
    fn viewport_regions_respect_scroll_dpi_source_and_overscan() {
        let canvas = Bounds::new(point(px(-40.), px(-5000.)), size(px(800.), px(10000.)));
        let clip = Bounds::new(point(px(40.), px(40.)), size(px(720.), px(640.)));
        let source = (1000, 12500);
        let v = Region::visible(canvas, clip, 1.25, source).unwrap();
        assert_eq!(
            v,
            Region {
                x: 100,
                y: 6300,
                w: 900,
                h: 800
            }
        );
        let padded = v.padded(source);
        assert_eq!(padded.x + padded.w, source.0);
        assert!(padded.covers(Region { y: 6396, ..v }));
        assert!(!padded.covers(Region { y: 6397, ..v }));
        assert!(Region::visible(canvas, clip, 1.5, source).unwrap().y > v.y);
    }

    #[test]
    fn extreme_displays_and_source_thresholds_respect_the_region_budget() {
        assert_eq!(overview_edge(size(px(1024.), px(730.)), 1.5), 2048);
        assert_eq!(overview_edge(size(px(1440.), px(800.)), 2.), 2880);
        assert_eq!(overview_edge(size(px(3000.), px(800.)), 2.), 4096);
        assert!(!oversized(8192, 1));
        assert!(oversized(8193, 1));
        assert!(!oversized(4000, 3000));
        assert!(oversized(4000, 3001));
        for (w, h) in [(7680., 4320.), (15000., 800.), (900., 16000.)] {
            let viewport = size(px(w), px(h));
            let cap = layout((6000, 5000), (4096, 3413), viewport, 1.25, true).limit;
            let w = (f32::from(cap.width) * 1.25).ceil() as u32;
            let h = (f32::from(cap.height) * 1.25).ceil() as u32;
            let region = Region { x: 0, y: 0, w, h }.padded((20000, 20000));
            assert!(region.w >= w && region.h >= h && !oversized(region.w, region.h));
        }
    }

    #[test]
    fn cancelling_keeps_one_decode_slot_and_only_the_latest_click() {
        let mut viewer = Viewer::default();
        for _ in 0..10 {
            let current = viewer.begin();
            viewer.queue("ignored", 1);
            assert!(viewer.queued.is_none());
            viewer.cancel_open();
            viewer.queue("old", 2);
            viewer.queue("new", 3);
            assert!(current.load(Ordering::Relaxed));
            assert!(Arc::ptr_eq(&current, viewer.opening.as_ref().unwrap()));
            assert_eq!(viewer.finish_open(), Some(("new".into(), 3)));
            assert!(viewer.opening.is_none());
        }
        viewer.begin();
        viewer.cancel_open();
        viewer.queue("dismissed", 4);
        viewer.cancel_open();
        assert!(viewer.finish_open().is_none());
    }

    #[test]
    fn compatibility_conversion_can_stop_between_rows() {
        let data =
            image::RgbaImage::from_raw(1, 3, vec![255, 0, 0, 128, 42, 14, 35, 0, 1, 2, 3, 255])
                .unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            opaque_bgra(data.clone(), || {
                calls.set(calls.get() + 1);
                calls.get() >= 2
            })
            .is_err()
        );
        assert_eq!(calls.get(), 2);
        assert_eq!(
            opaque_bgra(data, || false).unwrap().into_raw(),
            [127, 127, 255, 255, 255, 255, 255, 255, 3, 2, 1, 255]
        );
    }

    #[test]
    fn changing_version_cancels_region_without_starting_another_worker() {
        let stop = Arc::new(AtomicBool::new(false));
        let mut viewer = Viewer {
            active: Some(stop.clone()),
            ..Default::default()
        };
        let next = viewer.begin();
        assert!(stop.load(Ordering::Relaxed));
        assert!(viewer.active.is_some());
        assert!(!next.load(Ordering::Relaxed));
    }
}

//! Transient single-image color inspection. The original preview stays
//! immutable for sampling, comparison, copy and version navigation.
use super::*;
use gpui::{Bounds, Pixels, Point};
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

mod filter;
mod panel;
#[cfg(test)]
mod tests;
use filter::Color;

#[derive(Clone, Copy)]
struct Sample {
    at: (u32, u32),
    color: Color,
}

#[derive(Default)]
pub(super) struct View {
    area: Rc<Cell<Bounds<Pixels>>>,
    sample: Option<Sample>,
    nearby: bool,
    held: bool,
    worker: Option<Arc<AtomicBool>>,
    filtered: Option<Tile>,
}

impl View {
    fn clear(&mut self, w: Option<&mut Window>, cx: &mut App) {
        if let Some(stop) = &self.worker {
            stop.store(true, Ordering::Release);
        }
        if let Some(image) = self.filtered.take() {
            cx.drop_image(image, w);
        }
        self.held = false;
    }

    fn visible<'a>(&'a self, source: &'a Tile) -> &'a Tile {
        if self.held {
            source
        } else {
            self.filtered.as_ref().unwrap_or(source)
        }
    }

    fn owns(&self, job: &Arc<AtomicBool>) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(job, active))
    }
}

fn pixel(area: Bounds<Pixels>, at: Point<Pixels>, dims: (u32, u32)) -> Option<(u32, u32)> {
    let axis = |d: Pixels, len: Pixels, n: u32| {
        if n == 0 || len <= px(0.) || d < px(0.) || d >= len {
            return None;
        }
        let coord = f32::from(d) / f32::from(len) * n as f32;
        coord.is_finite().then(|| (coord.floor() as u32).min(n - 1))
    };
    Some((
        axis(at.x - area.left(), area.size.width, dims.0)?,
        axis(at.y - area.top(), area.size.height, dims.1)?,
    ))
}

fn sample(source: &[u8], dims: (u32, u32), at: (u32, u32)) -> Option<Sample> {
    if at.0 >= dims.0 || at.1 >= dims.1 || viewer::oversized(dims.0, dims.1) {
        return None;
    }
    let start = ((at.1 * dims.0 + at.0) * 4) as usize;
    let color = Color(source.get(start..start + 3)?.try_into().ok()?);
    Some(Sample { at, color })
}

impl Preview {
    pub(super) fn tone_available(&self) -> bool {
        (self.width, self.height) == (self.item.width, self.item.height)
            && !viewer::oversized(self.width, self.height)
    }

    pub(super) fn displayed_image(&self) -> Tile {
        self.tone
            .as_ref()
            .map_or(&self.image, |v| v.visible(&self.image))
            .clone()
    }
}

impl Gallery {
    pub(super) fn release_tone(&mut self, w: Option<&mut Window>, cx: &mut App) {
        if let Some(mut view) = self.preview.as_mut().and_then(|p| p.tone.take()) {
            view.clear(w, cx);
        }
    }

    pub(super) fn exit_tone(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.release_tone(Some(w), cx);
        self.message.clear();
        // The focused color control disappears with this footer. Keep Esc
        // and version navigation attached to the original preview.
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn hold_tone(&mut self, held: bool, cx: &mut Context<Self>) {
        if let Some(view) = self.preview.as_mut().and_then(|p| p.tone.as_mut())
            && view.held != held
            && (!held || view.filtered.is_some())
        {
            view.held = held;
            cx.notify();
        }
    }

    fn enable_tone(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(p) = &mut self.preview else { return };
        if !p.tone_available() || p.tone.is_some() {
            return;
        }
        p.tone = Some(View {
            nearby: true,
            ..Default::default()
        });
        w.focus(&self.focus, cx);
        self.redraw_tone(cx);
    }

    pub(super) fn pick_tone(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(p) = &mut self.preview else { return };
        let Some(view) = &mut p.tone else { return };
        let dims = (p.width, p.height);
        if let Some(point) = pixel(view.area.get(), at, dims)
            && let Some(source) = p.image.as_bytes(0)
            && let Some(s) = sample(source, dims, point)
        {
            let same = view
                .sample
                .is_some_and(|previous| previous.color == s.color);
            view.sample = Some(s);
            if !same {
                self.redraw_tone(cx);
            }
        }
    }

    fn tune_tone(&mut self, nearby: Option<bool>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(v) = self.preview.as_mut().and_then(|p| p.tone.as_mut()) else {
            return;
        };
        if let Some(nearby) = nearby {
            if v.nearby == nearby {
                return;
            }
            v.nearby = nearby;
            if v.sample.is_none() {
                cx.notify();
                return;
            }
        } else {
            v.sample = None;
        }
        self.redraw_tone(cx);
    }

    fn redraw_tone(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.preview else { return };
        let Some(view) = &mut p.tone else { return };
        view.clear(None, cx);
        self.message.clear();
        cx.notify();
        // A later pick replaces the pending sample, never runs alongside it.
        if view.worker.is_some() {
            return;
        }
        let job = Arc::new(AtomicBool::new(false));
        view.worker = Some(job.clone());
        let original = p.image.clone();
        let dims = (p.width, p.height);
        let color = view.sample.map(|s| s.color);
        let nearby = view.nearby;
        cx.spawn(async move |this, cx| {
            let cancel = job.clone();
            let data = cx
                .background_spawn(async move {
                    filter::render(original.as_bytes(0)?, dims, color, nearby, || {
                        cancel.load(Ordering::Acquire)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this.preview.as_mut().and_then(|p| p.tone.as_mut()) else {
                    return;
                };
                if !view.owns(&job) {
                    return;
                }
                view.worker = None;
                if job.load(Ordering::Acquire) {
                    this.redraw_tone(cx);
                    return;
                }
                if let Some(data) = data {
                    view.filtered = Some(tile(data));
                } else {
                    this.release_tone(None, cx);
                    this.message = platform_win::locale::pick(
                        "颜色预览失败，已恢复成品",
                        "Color preview unavailable. Showing the finished image.",
                        "顏色預覽失敗，已恢復成品",
                    )
                    .into();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

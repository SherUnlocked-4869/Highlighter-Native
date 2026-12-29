//! Inspect the surface fill itself. The list entries and modal dimmer have
//! different bounds, and a bordered quad may have several edge draw calls.
use gpui::{Bounds, Pixels, VisualTestContext};

pub(crate) fn fills(cx: &mut VisualTestContext, rect: Bounds<Pixels>) -> Vec<f32> {
    cx.update(|w, _| {
        let rect = rect.scale(w.scale_factor());
        let mut drawn: Vec<_> = w
            .painted_quads()
            .into_iter()
            .filter(|q| q.bounds == rect)
            .filter_map(|q| q.background.as_solid().map(|bg| bg.a))
            .filter(|&alpha| alpha > 0.)
            .collect();
        drawn.dedup();
        drawn
    })
}

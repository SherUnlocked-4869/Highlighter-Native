//! A stationary pointer gets one small native-resolution crop. GPUI cancels
//! the tooltip on scroll or exit. Never start a decode for every mouse move.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Request {
    pub item: Item,
    pub rect: [u32; 4],
    pub cancel: Arc<AtomicBool>,
    pub output: WeakEntity<Peek>,
}

#[derive(Default)]
pub(super) struct Peek {
    pub image: Option<Tile>,
}

impl Render for Peek {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().when_some(self.image.as_ref(), |d, image| {
            let size = image.size(0);
            let dpi = w.scale_factor();
            d.p(px(4.))
                .rounded(general::edge(6.))
                .bg(rgb(0xffffff))
                .shadow_lg()
                .child(
                    gpui::img(image.clone())
                        .w(px(size.width.0 as f32 / dpi))
                        .h(px(size.height.0 as f32 / dpi)),
                )
        })
    }
}

fn crop(source: (u32, u32), width: f32, delta: (f32, f32), dpi: f32) -> Option<[u32; 4]> {
    let (w, h) = source;
    let scale = (width / w as f32)
        .min(thumbnails::HEIGHT / h as f32)
        .min(1. / dpi);
    if scale <= 0. || scale * dpi >= 1. {
        return None;
    }
    let cw = w.min((360. * dpi).round() as u32).min(768);
    let ch = h.min((200. * dpi).round() as u32).min(420);
    let start = |delta: f32, available: u32| {
        (available as f32 * 0.5 + delta / scale)
            .round()
            .clamp(0., available as f32) as u32
    };
    Some([start(delta.0, w - cw), start(delta.1, h - ch), cw, ch])
}

pub(super) fn show(
    gallery: &WeakEntity<Gallery>,
    index: usize,
    token: u64,
    w: &mut Window,
    cx: &mut App,
) -> gpui::AnyView {
    let cancel = Arc::new(AtomicBool::new(false));
    let output = cx.new(|cx: &mut Context<Peek>| {
        let stop = cancel.clone();
        cx.on_release(move |peek, cx| {
            stop.store(true, Ordering::Relaxed);
            if let Some(image) = peek.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Peek::default()
    });
    let _ = gallery.update(cx, |this, cx| {
        if this.busy || this.review_active() || !w.is_visible() || !this.thumbs.visible(token) {
            return;
        }
        let Some(item) = this
            .items
            .get(index)
            .filter(|i| i.thumbnail_token() == token)
        else {
            return;
        };
        let Some(pos) = this.shown().iter().position(|&i| i == index) else {
            return;
        };
        let Some(row) = this.list.bounds_for_item(pos / this.cols) else {
            return;
        };
        let stride = (f32::from(row.size.width) + thumbnails::GAP) / this.cols as f32;
        let width = stride - thumbnails::GAP - 2.;
        let mouse = w.mouse_position() - row.origin;
        let delta = (
            f32::from(mouse.x) - (pos % this.cols) as f32 * stride - 1. - width * 0.5,
            f32::from(mouse.y) - 1. - thumbnails::HEIGHT * 0.5,
        );
        let Some(rect) = crop((item.width, item.height), width, delta, w.scale_factor()) else {
            return;
        };
        this.thumbs.peek = Some(Request {
            item: item.clone(),
            rect,
            cancel,
            output: output.downgrade(),
        });
        this.read_thumbnails(cx);
    });
    output.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_maps_letterboxed_image_to_a_bounded_one_to_one_crop() {
        assert_eq!(crop((240, 160), 300., (0., 0.), 1.5), None);
        assert_eq!(
            crop((1920, 1080), 300., (0., 0.), 1.5),
            Some([690, 390, 540, 300])
        );
        assert_eq!(
            crop((1080, 16000), 300., (0., 79.), 1.25),
            Some([315, 15750, 450, 250])
        );
        assert_eq!(
            crop((16000, 1080), 300., (-150., 0.), 3.),
            Some([0, 330, 768, 420])
        );
    }
}

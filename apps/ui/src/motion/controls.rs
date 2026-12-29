//! Geometry belongs to the live control. No detached copies of form contents.
use super::*;
use gpui::{PathBuilder, point};

#[derive(Clone, Copy)]
struct Travel {
    from: f32,
    to: f32,
    timing: Option<(Instant, f32)>,
}

impl Travel {
    fn at(value: f32) -> Self {
        Self { from: value, to: value, timing: None }
    }

    fn position(&self, now: Instant) -> f32 {
        let Some((at, ms)) = self.timing else { return self.to };
        let t = (now.duration_since(at).as_secs_f32() * 1000. / ms).min(1.);
        self.to + (self.from - self.to) * (1. - t).powi(3)
    }

    fn follow(&mut self, target: f32, ms: f32, w: &Window, cx: &App) -> f32 {
        if self.timing.is_none() && self.to == target { return target; }
        // A reversal starts on the old curve. Expanding and collapsing can
        // have different durations, even at the exact same point in time.
        let now = cx.background_executor().now();
        let value = self.position(now);
        if (value - target).abs() < 0.001 || cx.reduce_motion() || !frame(w) {
            *self = Self::at(target);
            return target;
        }
        if target != self.to {
            *self = Self { from: value, to: target, timing: Some((now, ms)) };
        }
        value
    }
}

// The selected child changes identity. This state has to outlive that child.
#[derive(Default)]
pub(crate) struct Indicator(Rc<Cell<Option<(usize, Travel)>>>);

impl Indicator {
    pub(crate) fn bar(&self, key: usize, vertical: bool, color: Rgba) -> Div {
        let slot = self.0.clone();
        div().flex_none()
            .when(vertical, |d| d.w(px(3.)).h(px(19.)))
            .when(!vertical, |d| d.w(px(24.)).h(px(3.)))
            .child(gpui::canvas(|_, _, _| (), move |mut bounds, _, w, cx| {
                let origin = if vertical { &mut bounds.origin.y } else { &mut bounds.origin.x };
                let target = f32::from(*origin);
                let (previous, mut travel) = slot.get().unwrap_or((key, Travel::at(target)));
                if previous == key {
                    // Scrolling and moving the pane are synchronous with the pointer.
                    travel.from += target - travel.to;
                    travel.to = target;
                } else if (target - travel.to).abs() > 320. {
                    travel = Travel::at(target - (target - travel.to).signum() * 48.);
                }
                *origin = px(travel.follow(target, 215., w, cx));
                slot.set(Some((key, travel)));
                w.paint_quad(gpui::quad(bounds, px(2.), color, px(0.), color, Default::default()));
            }).size_full())
    }
}

pub(crate) fn fraction(id: &'static str, active: bool, w: &mut Window, cx: &App) -> f32 {
    let target = if active { 1. } else { 0. };
    w.with_global_id(id.into(), |id, w| {
        w.with_element_state(id, |state: Option<Travel>, w| {
            let mut travel = state.unwrap_or_else(|| Travel::at(target));
            (travel.follow(target, 155., w, cx), travel)
        })
    })
}

/// Move only the artwork, never the focus ring or the clickable rectangle.
#[derive(gpui::IntoElement)]
struct Lift(Div, bool, f32);

impl RenderOnce for Lift {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let dy = fraction("icon-height", self.1, w, cx) * self.2;
        self.0.relative().top(px(-dy))
    }
}

pub(crate) fn lift(icon: Div, active: bool, distance: f32) -> impl IntoElement {
    Lift(icon, active, distance)
}

pub(crate) fn chevron(open: bool, color: Rgba) -> Div {
    div().flex_none().size(px(14.)).child(gpui::canvas(|_, _, _| (), move |area, _, w, cx| {
        let angle = std::f32::consts::PI * fraction("chevron", open, w, cx);
        let (s, c) = angle.sin_cos();
        let center = area.center();
        let corner = |x: f32, y: f32| point(center.x + px(x*c - y*s), center.y + px(x*s + y*c));
        let mut path = PathBuilder::stroke(px(1.45));
        path.move_to(corner(-4.2, -2.));
        path.line_to(corner(0., 2.));
        path.line_to(corner(4.2, -2.));
        if let Ok(path) = path.build() { w.paint_path(path, color); }
    }).size_full())
}

/// Only the measured height survives closing. Dropping the actual child on
/// close makes text fields, key handlers and commands unreachable immediately.
#[derive(Default, Clone)]
pub(crate) struct Fold {
    height: Rc<Cell<f32>>,
    travel: Rc<Cell<Option<Travel>>>,
}

impl Fold {
    pub(crate) fn panel(&self, content: Option<Div>, jump: bool) -> impl IntoElement + use<> {
        FoldBody { state: self.clone(), content, jump }
    }
}

#[derive(gpui::IntoElement)]
struct FoldBody {
    state: Fold,
    content: Option<Div>,
    jump: bool,
}

impl RenderOnce for FoldBody {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.content.is_some();
        let size = self.state.height;
        let height = if open { size.get().max(1.) } else { 0. };
        // A previously open section may mount without a measurement. Paint
        // it at natural height, then adopt the measurement without a tween.
        let mut travel = self.state.travel.get().unwrap_or_else(|| Travel::at(height));
        if self.jump {
            travel = Travel::at(height);
        } else if travel.to > 0. && travel.timing.is_none() {
            travel = Travel::at(size.get().max(1.));
        }
        let h = travel.follow(height, if open { 220. } else { 155. }, w, cx);
        self.state.travel.set(Some(travel));
        let mut shell = div().w_full().flex_none().overflow_hidden();
        if !open {
            return shell.h(px(h));
        }
        // A settled frame also covers inactive windows and the frame budget fallback.
        // Leave these unconstrained even before the first height measurement.
        if h != height {
            shell = shell.h(px(h.max(1.))).opacity(0.4 + 0.6 * (h / height).min(1.));
        }
        shell.on_children_prepainted(move |children, _, _| {
            if let Some(bounds) = children.first() {
                size.set(f32::from(bounds.size.height));
            }
        }).children(self.content.map(|body| body.flex_none()))
    }
}

//! Draw the connectors behind the task buttons. Adjacent columns use
//! cubic links. Long links take the gap between rows, avoiding task titles.
use super::*;
use gpui::{PathBuilder, PathStyle, StrokeOptions, point};
use map::{STEP_Y, WIDTH};

pub(super) struct Link {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub skip: bool,
    pub selected: bool,
    pub done: bool,
}

pub(super) fn wires(mut links: Vec<Link>, scale: f32) -> impl IntoElement {
    let c = colors();
    links.sort_by_key(|e| e.selected);
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let center = bounds.center();
            let at = |x: f32, y: f32| point(center.x + px(x * scale), center.y + px(y * scale));
            for edge in links {
                let ink = if edge.selected {
                    c.link
                } else if edge.done {
                    c.success
                } else {
                    c.outline
                };
                let mut path =
                    PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
                        line_width: if edge.selected { 2.25 } else { 1.45 },
                        ..Default::default()
                    }));
                let (x, y) = (edge.from[0] + WIDTH / 2., edge.from[1]);
                let (u, v) = (edge.to[0] - WIDTH / 2. - 2., edge.to[1]);
                path.move_to(at(x, y));
                if edge.skip {
                    let lane = v + if y < v { -STEP_Y / 2. } else { STEP_Y / 2. };
                    for (a, b) in [
                        (x + 14., y),
                        (x + 14., lane),
                        (u - 16., lane),
                        (u - 16., v),
                        (u, v),
                    ] {
                        path.line_to(at(a, b));
                    }
                } else {
                    let mid = (x + u) * 0.5;
                    path.cubic_bezier_to(at(u, v), at(mid, y), at(mid, v));
                }
                path.move_to(at(u - 6., v - 4.));
                path.line_to(at(u, v));
                path.line_to(at(u - 6., v + 4.));
                if let Ok(path) = path.build() {
                    w.paint_path(path, rgb(ink));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

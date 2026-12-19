//! Small line illustrations for the five capture modes. Animate the geometry,
//! not the card, so adjacent labels and shortcut targets remain still.
use super::*;
use gpui::{LineCap, PathBuilder, PathStyle, StrokeOptions, point};

pub(super) fn draw(command: usize, color: gpui::Rgba, pointed: bool) -> Div {
    div().size(px(26.)).child(gpui::canvas(|_, _, _| (), move |bounds, _, w, cx| {
        let t = motion::fraction("scope-icon", pointed, w, cx);
        let at = |x: f32, y: f32| point(bounds.left() + px(x + 1.), bounds.top() + px(y + 1.));
        let mut pen = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: 1.65, line_cap: LineCap::Round, ..Default::default()
        }));
        let mut line = |points: &[(f32, f32)]| {
            pen.move_to(at(points[0].0, points[0].1));
            for &(x,y) in &points[1..] { pen.line_to(at(x,y)); }
        };
        let mut rect = |x, y, width, height, radius| {
            let frame = gpui::Bounds::new(at(x, y), size(px(width), px(height)));
            w.paint_quad(gpui::quad(frame, px(radius), color.alpha(0.08), px(1.55), color, Default::default()));
        };
        match command {
            CAPTURE => {
                let ij = 3. - t * 1.75;
                for x in [ij, 24. - ij] {
                    for y in [ij, 24. - ij] {
                        let u = if x < 12. { 5. } else { -5. };
                        let v = if y < 12. { 5. } else { -5. };
                        line(&[(x+u, y), (x, y), (x, y+v)]);
                    }
                }
                line(&[(9.,12.), (15.,12.)]);
                line(&[(12.,9.), (12.,15.)]);
            }
            REGION_FULL => {
                rect(2.-t, 3.5-t, 20.+2.*t, 13.5+t, 2.5);
                line(&[(12.,17.), (12.,21.)]);
                line(&[(7.,21.), (17.,21.)]);
            }
            REGION_FOCUS => {
                line(&[(3.+2.*t,15.), (2.+2.*t,15.), (2.+2.*t,3.), (17.+2.*t,3.), (17.+2.*t,5.)]);
                let x = 6. - t * 2.;
                rect(x, 7.+t, 16., 13., 2.);
                line(&[(x,11.+t), (x+16.,11.+t)]);
            }
            REGION_DELAY => {
                rect(3.5, 5., 17., 17., 8.5);
                line(&[(9.,2.), (15.,2.)]);
                line(&[(12.,2.), (12.,5.)]);
                let angle = 0.25 + t * 1.95;
                line(&[(12.,13.5), (12. + 5.*angle.sin(), 13.5 - 5.*angle.cos())]);
            }
            _ => {
                rect(5., 1.5, 14., 21., 2.3);
                let y = 6. + 2.75*t;
                line(&[(12.,y), (12.,y+10.)]);
                line(&[(8.5,y+6.5), (12.,y+10.), (15.5,y+6.5)]);
            }
        }
        if let Ok(path) = pen.build() { w.paint_path(path, color); }
    }).size_full())
}

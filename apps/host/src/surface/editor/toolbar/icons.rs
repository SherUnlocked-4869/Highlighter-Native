//! Rasterize directly to the monitor's physical icon size. AlphaBlend must
//! never stretch an 18 px bitmap when the toolbar is scaled by Windows.
use super::*;

const DESIGN: usize = 18;
const SLOTS: usize = 64;
type Point = (i32, i32);
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::surface) enum Glyph {
    Command(Action),
    Search,
    Back,
    Up,
    Down,
    Forward,
    Check,
    Vertical,
    Horizontal,
    SelectRegion,
    Disk,
}

type Key = (Glyph, u32, u32);

// 0 = transparent, 1 = button foreground, 2 = annotation swatch.
struct Drawing {
    side: usize,
    samples: usize,
    grid: usize,
    mask: Vec<u8>,
}
impl Drawing {
    fn new(side: usize) -> Self {
        let samples = if side <= 30 { 8 } else { 4 };
        let grid = side * samples;
        Self {
            side,
            samples,
            grid,
            mask: vec![0; grid * grid],
        }
    }

    fn stroke(&mut self, a: Point, b: Point, width: f32, ink: u8) {
        let (x, y) = (a.0 as f32 + 0.5, a.1 as f32 + 0.5);
        let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
        let length = (dx * dx + dy * dy).max(1.);
        let radius = width * 0.5;
        let scale = self.grid as f32 / DESIGN as f32;
        let step = 1. / scale;
        let span = |p: i32, q: i32| {
            let start = ((p.min(q) as f32 + 0.5 - radius) * scale).floor().max(0.) as usize;
            let end = ((p.max(q) as f32 + 0.5 + radius) * scale).ceil() as usize;
            start..end.min(self.grid)
        };
        let cols = span(a.0, b.0);
        // For a diagonal, intersect this scanline with the infinite strip
        // around the segment. The final distance test still draws round caps.
        let band = if dx.abs() > width && dy.abs() > width {
            Some((dx / dy, radius * length.sqrt() / dy.abs()))
        } else {
            None
        };
        for row in span(a.1, b.1) {
            let v = (row as f32 + 0.5) * step - y;
            let range = if let Some((slope, half)) = band {
                let center = x + v * slope;
                let left = ((center - half) * scale).floor() as usize;
                let right = ((center + half) * scale).ceil() as usize;
                cols.start.max(left)..cols.end.min(right)
            } else {
                cols.clone()
            };
            for col in range {
                let u = (col as f32 + 0.5) * step - x;
                let t = ((u * dx + v * dy) / length).clamp(0., 1.);
                let (i, j) = (u - t * dx, v - t * dy);
                if i * i + j * j <= radius * radius {
                    self.mask[row * self.grid + col] = ink;
                }
            }
        }
    }
    fn path(&mut self, points: &[Point]) {
        for pair in points.windows(2) {
            self.stroke(pair[0], pair[1], 1.4, 1);
        }
    }
    fn frame(&mut self, l: i32, t: i32, r: i32, b: i32) {
        self.path(&[(l, t), (r, t), (r, b), (l, b), (l, t)]);
    }
    fn bar(&mut self, l: i32, r: i32, y: i32) {
        self.stroke((l, y), (r, y), 1.4, 1);
    }
    fn dot(&mut self, p: Point, size: f32, ink: u8) {
        self.stroke(p, p, size, ink);
    }
    fn plus(&mut self, x: i32, y: i32, r: i32) {
        self.bar(x - r, x + r, y);
        self.path(&[(x, y - r), (x, y + r)]);
    }
    fn page(&mut self) {
        self.path(&[(3, 16), (3, 1), (10, 1), (14, 5), (14, 16), (3, 16)]);
        self.path(&[(10, 1), (10, 5), (14, 5)]);
    }
    fn clipboard(&mut self) {
        self.path(&[
            (4, 2),
            (3, 2),
            (2, 3),
            (2, 15),
            (3, 16),
            (14, 16),
            (15, 15),
            (15, 3),
            (14, 2),
            (13, 2),
        ]);
        self.frame(6, 1, 11, 4);
    }
    fn corners(&mut self) {
        for x in [1, 16] {
            for y in [1, 16] {
                self.path(&[
                    (if x == 1 { 4 } else { 13 }, y),
                    (x, y),
                    (x, if y == 1 { 4 } else { 13 }),
                ]);
            }
        }
    }
    fn tool(&mut self, tool: Tool) {
        match tool {
            Tool::Select => self.path(&[(1, 8), (15, 2), (9, 16), (6, 11), (1, 8)]),
            Tool::Box => self.path(&[
                (2, 1),
                (15, 1),
                (16, 2),
                (16, 15),
                (15, 16),
                (2, 16),
                (1, 15),
                (1, 2),
                (2, 1),
            ]),
            Tool::Ellipse => {
                self.dot((8, 8), 16.5, 1);
                self.dot((8, 8), 13.7, 0);
            }
            Tool::Arrow => {
                self.path(&[(2, 15), (15, 2), (8, 2)]);
                self.path(&[(15, 2), (15, 9)]);
            }
            Tool::Line => self.path(&[(2, 15), (15, 2)]),
            Tool::Pen => {
                self.path(&[(1, 16), (3, 11), (13, 1), (16, 4), (6, 14), (1, 16)]);
                self.path(&[(3, 11), (6, 14)]);
                self.path(&[(11, 3), (14, 6)]);
            }
            Tool::Highlight => {
                self.path(&[
                    (2, 13),
                    (12, 1),
                    (14, 1),
                    (16, 3),
                    (16, 5),
                    (7, 15),
                    (4, 15),
                    (2, 13),
                ]);
                self.path(&[(5, 10), (9, 13)]);
                self.stroke((1, 16), (3, 14), 1.9, 1);
            }
            Tool::Mosaic => {
                for x in [1, 7, 13] {
                    for y in [1, 7, 13] {
                        self.frame(x, y, x + 3, y + 3);
                    }
                }
            }
            Tool::Mask => {
                self.frame(1, 3, 16, 14);
                self.stroke((5, 8), (12, 8), 5.0, 1);
            }
            Tool::Text => {
                self.path(&[(4, 6), (4, 4), (13, 4), (13, 6)]);
                self.stroke((8, 4), (8, 14), 1.65, 1);
                self.bar(6, 10, 14);
            }
            Tool::Serial => {
                self.path(&[(1, 6), (3, 5), (3, 12)]);
                self.path(&[(6, 6), (7, 5), (9, 5), (10, 6), (10, 7), (6, 12), (10, 12)]);
                self.path(&[
                    (12, 6),
                    (13, 5),
                    (15, 5),
                    (16, 6),
                    (16, 7),
                    (15, 8),
                    (14, 8),
                    (15, 8),
                    (16, 9),
                    (16, 11),
                    (15, 12),
                    (13, 12),
                    (12, 11),
                ]);
            }
            Tool::Watermark => {
                self.path(&[
                    (8, 1),
                    (13, 7),
                    (14, 10),
                    (14, 12),
                    (13, 14),
                    (11, 16),
                    (6, 16),
                    (4, 14),
                    (3, 12),
                    (3, 10),
                    (4, 7),
                    (8, 1),
                ]);
                self.path(&[(6, 10), (6, 12), (8, 14)]);
            }
            Tool::Lens => {
                // The capture tool is a magnifier with a plus in the lens.
                self.dot((7, 7), 13.5, 1);
                self.dot((7, 7), 11.1, 0);
                self.stroke((12, 12), (16, 16), 2.2, 1);
                self.plus(7, 7, 3);
            }
        }
    }
    fn parameter(&mut self, p: Parameter) {
        use Parameter::*;
        match p {
            Fill(level) => {
                self.tool(Tool::Box);
                if level != 0 {
                    for x in 2..if level == 1 { 9 } else { 16 } {
                        self.path(&[(x, 2), (x, 15)]);
                    }
                }
            }
            Dash(0) => self.bar(1, 16, 8),
            Dash(1) => {
                for x in [1, 7, 13] {
                    self.bar(x, x + 3, 8);
                }
            }
            Dash(_) => {
                for x in [1, 5, 9, 13, 17] {
                    self.dot((x, 8), 1.8, 1);
                }
            }
            Radius(0) => self.path(&[(2, 15), (2, 2), (15, 2)]),
            Radius(4) => self.path(&[(2, 15), (2, 6), (3, 3), (6, 2), (15, 2)]),
            Radius(_) => self.path(&[(2, 15), (2, 11), (3, 7), (5, 5), (7, 3), (11, 2), (15, 2)]),
            StartHead | EndHead => {
                self.bar(2, 15, 8);
                let sign = if p == StartHead { 1 } else { -1 };
                for i in 0..5 {
                    let x = if sign == 1 { 2 + i } else { 15 - i };
                    self.path(&[(x, 8 - i), (x, 8 + i)]);
                }
            }
            Alpha(value) => {
                self.tool(Tool::Watermark);
                if value != 18 {
                    for y in (if value == 28 { 10 } else { 4 })..=15 {
                        let edge = if y < 9 {
                            3 + (9 - y) * 2 / 3
                        } else {
                            3 + (y - 12).max(0) / 2
                        };
                        self.bar(edge, 17 - edge, y);
                    }
                }
            }
            Bold => {
                self.stroke((5, 3), (5, 14), 2.5, 1);
                for path in [
                    &[(5, 3), (11, 3), (13, 5), (13, 6), (11, 8), (5, 8)][..],
                    &[(10, 8), (13, 10), (13, 12), (11, 14), (5, 14)],
                ] {
                    for pair in path.windows(2) {
                        self.stroke(pair[0], pair[1], 2., 1);
                    }
                }
            }
        }
    }
    fn glyph(&mut self, glyph: Glyph) -> bool {
        match glyph {
            Glyph::Command(action) => return self.draw(action),
            Glyph::Search => {
                self.dot((7, 7), 12.4, 1);
                self.dot((7, 7), 9.6, 0);
                self.path(&[(11, 11), (15, 15)]);
            }
            Glyph::Back => {
                self.bar(3, 15, 8);
                self.path(&[(8, 3), (3, 8), (8, 13)]);
            }
            Glyph::Up => self.path(&[(4, 11), (9, 6), (14, 11)]),
            Glyph::Down => self.path(&[(4, 6), (9, 11), (14, 6)]),
            Glyph::Forward => self.path(&[(7, 5), (11, 9), (7, 13)]),
            Glyph::Check => self.path(&[(3, 9), (7, 13), (15, 5)]),
            Glyph::Vertical => {
                self.path(&[(4, 6), (9, 1), (14, 6)]);
                self.path(&[(4, 11), (9, 16), (14, 11)]);
                self.path(&[(9, 1), (9, 16)]);
            }
            Glyph::Horizontal => {
                self.path(&[(6, 4), (1, 9), (6, 14)]);
                self.path(&[(11, 4), (16, 9), (11, 14)]);
                self.bar(1, 16, 9);
            }
            Glyph::SelectRegion => {
                self.frame(4, 4, 13, 13);
                self.path(&[(9, 1), (9, 16)]);
                self.bar(1, 16, 9);
            }
            Glyph::Disk => {
                self.path(&[(2, 2), (12, 2), (15, 5), (15, 15), (2, 15), (2, 2)]);
                self.path(&[(5, 2), (5, 6), (11, 6), (11, 2)]);
                self.path(&[(5, 15), (5, 10), (12, 10), (12, 15)]);
            }
        }
        true
    }
    fn draw(&mut self, action: Action) -> bool {
        match action {
            Action::Param(p) => self.parameter(p),
            Action::Options(Choices::Drawing) => self.tool(Tool::Pen),
            Action::Measure => {
                self.frame(1, 4, 16, 13);
                for x in [4, 7, 10, 13] {
                    self.path(&[(x, 4), (x, if x == 7 { 9 } else { 7 })]);
                }
            }
            Action::ReviewCopy => {
                self.path(&[
                    (1, 8),
                    (4, 4),
                    (8, 3),
                    (12, 4),
                    (16, 8),
                    (12, 12),
                    (8, 13),
                    (4, 12),
                    (1, 8),
                ]);
                self.dot((8, 8), 4.5, 1);
            }
            Action::Options(Choices::Line) => {
                self.bar(1, 16, 4);
                for x in [1, 7, 13] {
                    self.bar(x, x + 3, 9);
                }
                for x in [1, 5, 9, 13, 17] {
                    self.dot((x, 14), 1.8, 1);
                }
            }
            Action::Options(Choices::Shape) => self.parameter(Parameter::Fill(1)),
            Action::Options(Choices::Ends) => self.parameter(Parameter::EndHead),
            Action::Options(Choices::Opacity) => self.parameter(Parameter::Alpha(28)),
            Action::Options(Choices::Style) => {
                for (x, y) in [(5, 4), (12, 9), (7, 14)] {
                    self.bar(1, 16, y);
                    self.dot((x, y), 4.6, 1);
                }
            }
            Action::Pick(tool) => self.tool(tool),
            Action::Privacy => {
                self.path(&[
                    (8, 1),
                    (15, 4),
                    (15, 8),
                    (14, 11),
                    (12, 14),
                    (8, 16),
                    (4, 14),
                    (2, 11),
                    (1, 8),
                    (1, 4),
                    (8, 1),
                ]);
                self.stroke((5, 8), (11, 8), 2.8, 1);
                self.stroke((8, 7), (8, 9), 1.1, 0);
            }
            Action::Palette | Action::Color(_) => {
                self.dot((8, 8), 14.5, 1);
                self.dot((8, 8), 12.4, 2);
            }
            Action::Sample => {
                // Screen colour is labelled HEX, independent of the swatch.
                self.path(&[(1, 5), (1, 12)]);
                self.path(&[(5, 5), (5, 12)]);
                self.bar(1, 5, 8);
                self.path(&[(11, 5), (7, 5), (7, 12), (11, 12)]);
                self.bar(7, 10, 8);
                self.path(&[(13, 5), (17, 12)]);
                self.path(&[(13, 12), (17, 5)]);
            }
            Action::Width(n) => self.stroke(
                (4, 8),
                (13, 8),
                match n {
                    ..=2 => 1.,
                    3..=4 => 2.,
                    _ => 3.6,
                },
                1,
            ),
            Action::Undo | Action::Redo => {
                let reflect = |x| if action == Action::Undo { x } else { 17 - x };
                let arc = [
                    (8, 2),
                    (11, 2),
                    (14, 4),
                    (15, 7),
                    (15, 10),
                    (14, 13),
                    (11, 15),
                    (7, 15),
                    (4, 13),
                    (2, 10),
                    (2, 7),
                ]
                .map(|(x, y)| (reflect(x), y));
                self.path(&arc);
                self.path(&[
                    (reflect(8), 0),
                    (reflect(5), 2),
                    (reflect(8), 4),
                    (reflect(8), 0),
                ]);
                self.dot((reflect(7), 2), 2.6, 1);
            }
            Action::Long => {
                self.path(&[(5, 5), (8, 2), (11, 5)]);
                self.path(&[(8, 2), (8, 15)]);
                self.path(&[(5, 12), (8, 15), (11, 12)]);
            }
            Action::RecordRegion => {
                self.frame(1, 5, 12, 14);
                self.path(&[(12, 8), (16, 5), (16, 14), (12, 11), (12, 8)]);
                self.dot((6, 9), 3.2, 1);
            }
            Action::Qr => {
                self.corners();
                for (x, y) in [(4, 4), (10, 4), (4, 10)] {
                    self.frame(x, y, x + 3, y + 3);
                }
                self.path(&[(10, 10), (11, 10), (11, 12), (13, 12), (13, 13)]);
                self.dot((10, 13), 1.4, 1);
                self.dot((13, 10), 1.4, 1);
            }
            Action::Table => {
                self.frame(1, 1, 16, 16);
                self.stroke((2, 3), (15, 3), 3., 1);
                for y in [4, 8, 12] {
                    self.bar(1, 16, y);
                }
                for x in [6, 11] {
                    self.path(&[(x, 4), (x, 16)]);
                }
            }
            Action::Ocr => {
                self.frame(1, 3, 16, 14);
                self.bar(4, 13, 6);
                self.bar(4, 13, 9);
                self.bar(4, 10, 12);
            }
            Action::Translate => {
                self.bar(1, 11, 4);
                self.path(&[(6, 1), (6, 4)]);
                self.path(&[(9, 4), (8, 7), (6, 10), (2, 13)]);
                self.path(&[(3, 6), (5, 9), (8, 11)]);
                self.path(&[(9, 16), (12, 7), (13, 7), (16, 16)]);
                self.bar(10, 15, 13);
            }
            Action::ImageTranslate => {
                self.path(&[(7, 14), (1, 14), (1, 2), (15, 2), (15, 6)]);
                self.dot((5, 6), 1.35, 1);
                self.path(&[(1, 12), (6, 9), (8, 10), (11, 6)]);
                self.path(&[(9, 16), (12, 8), (13, 8), (16, 16)]);
                self.bar(10, 15, 13);
            }
            Action::Document => {
                self.page();
                for y in [7, 10] {
                    self.bar(6, 11, y);
                }
                self.bar(6, 9, 13);
            }
            Action::Annotate => {
                self.stroke((4, 12), (8, 2), 1.8, 1);
                self.stroke((8, 2), (12, 12), 1.8, 1);
                self.bar(5, 11, 9);
                self.stroke((3, 15), (14, 15), 2., 1);
            }
            Action::ConvertMenu | Action::Convert(_) => {
                self.page();
                self.plus(8, 10, 3);
            }
            Action::Pin => {
                self.path(&[
                    (10, 1),
                    (16, 7),
                    (14, 7),
                    (10, 11),
                    (10, 14),
                    (3, 7),
                    (6, 7),
                    (10, 3),
                    (10, 1),
                ]);
                self.path(&[(1, 16), (6, 11)]);
                self.path(&[(10, 3), (14, 7)]);
            }
            Action::PinCopy => {
                // Leave the bottom-right quadrant for the overlapping sheets.
                self.path(&[
                    (8, 1),
                    (12, 5),
                    (10, 5),
                    (7, 8),
                    (7, 11),
                    (2, 6),
                    (5, 6),
                    (8, 3),
                    (8, 1),
                ]);
                self.path(&[(1, 12), (4, 9)]);
                self.frame(11, 8, 16, 13);
                self.path(&[(9, 11), (9, 16), (14, 16)]);
            }
            Action::LivePin => {
                self.frame(1, 3, 16, 14);
                self.frame(9, 9, 14, 12);
                self.stroke((10, 10), (13, 10), 2.8, 1);
            }
            Action::Save => {
                self.path(&[(1, 11), (1, 15), (2, 16), (15, 16), (16, 15), (16, 11)]);
                self.path(&[(4, 7), (8, 11), (12, 7)]);
                self.path(&[(8, 1), (8, 11)]);
            }
            Action::Copy => {
                self.path(&[
                    (6, 1),
                    (15, 1),
                    (16, 2),
                    (16, 11),
                    (15, 12),
                    (6, 12),
                    (5, 11),
                    (5, 2),
                    (6, 1),
                ]);
                self.path(&[
                    (3, 5),
                    (2, 5),
                    (1, 6),
                    (1, 15),
                    (2, 16),
                    (11, 16),
                    (12, 15),
                    (12, 14),
                ]);
            }
            Action::Close => {
                self.path(&[(3, 3), (14, 14)]);
                self.path(&[(14, 3), (3, 14)]);
            }
            Action::OutputStyle => {
                self.frame(1, 4, 16, 9);
                self.frame(4, 9, 13, 14);
            }
            Action::Pdf => {
                self.path(&[(4, 5), (4, 2), (13, 2), (13, 5)]);
                self.path(&[(4, 12), (1, 12), (1, 6), (16, 6), (16, 12), (13, 12)]);
                self.frame(4, 10, 13, 15);
                self.dot((13, 8), 1.5, 1);
            }
            Action::Split => {
                self.frame(1, 2, 16, 15);
                for x in [3, 7, 11, 15] {
                    self.bar(x - 1, x, 8);
                }
            }
            Action::Arrange | Action::Layer(_) => {
                self.path(&[(1, 5), (8, 1), (16, 5), (8, 9), (1, 5)]);
                self.path(&[(1, 9), (8, 13), (16, 9)]);
                self.path(&[(1, 12), (8, 16), (16, 12)]);
            }
            Action::Delete => {
                self.bar(2, 15, 4);
                self.path(&[(6, 4), (6, 2), (11, 2), (11, 4)]);
                self.path(&[(4, 4), (5, 16), (12, 16), (13, 4)]);
                for x in [7, 10] {
                    self.path(&[(x, 7), (x, 13)]);
                }
            }
            Action::Collect => {
                self.frame(1, 2, 16, 15);
                self.dot((5, 6), 2.8, 1);
                self.path(&[(1, 13), (6, 9), (9, 11), (12, 8), (16, 12)]);
            }
            Action::Recognize => {
                self.clipboard();
                self.bar(5, 12, 7);
                self.bar(5, 12, 10);
                self.bar(5, 9, 13);
            }
            Action::Todo => {
                self.frame(1, 1, 16, 16);
                self.path(&[(4, 8), (7, 11), (13, 5)]);
            }
            Action::More => {
                for x in [3, 8, 13] {
                    self.dot((x, 8), 2.5, 1);
                }
            }
            _ => return false,
        }
        true
    }

    fn resolve(&self, color: u32, accent: u32, pixels: &mut [u32]) {
        match self.samples {
            8 => self.resolve_at::<8>(color, accent, pixels),
            4 => self.resolve_at::<4>(color, accent, pixels),
            _ => unreachable!(),
        }
    }

    // A new menu needs dozens of different icons on its first paint. Fixed
    // blocks let the compiler sum the two inks without a histogram lookup
    // per sample, keeping the original subpixel coverage and rounding.
    fn resolve_at<const N: usize>(&self, color: u32, accent: u32, pixels: &mut [u32]) {
        let samples = (N * N) as u32;
        for (y, row) in pixels.chunks_exact_mut(self.side).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                let start = y * self.grid * N + x * N;
                let (mut foreground, mut swatch) = (0u32, 0u32);
                for line in 0..N {
                    let at = start + line * self.grid;
                    for &ink in &self.mask[at..at + N] {
                        foreground += u32::from(ink == 1);
                        swatch += u32::from(ink == 2);
                    }
                }
                // Win32 COLORREF is 00BBGGRR. The top-down DIB expects AARRGGBB.
                let channel = |shift: u32| {
                    let a = ((color >> shift) & 255) * foreground;
                    let b = ((accent >> shift) & 255) * swatch;
                    (a + b + samples / 2) / samples
                };
                let alpha = ((foreground + swatch) * 255 + samples / 2) / samples;
                *pixel = (alpha << 24) | (channel(0) << 16) | (channel(8) << 8) | channel(16);
            }
        }
    }
}

// Keep one atlas and scratch mask per drawing thread, replacing them on
// monitor scale changes. Color and hover variants share the same slots.
struct Atlas {
    bitmap: platform_win::MemoryBitmap,
    bits: *mut u32,
    keys: [Option<Key>; SLOTS],
    next: usize,
    drawing: Drawing,
}
impl Atlas {
    fn new(target: HDC, side: usize) -> Option<Self> {
        let width = i32::try_from(side).ok()?;
        let height = i32::try_from(side.checked_mul(SLOTS)?).ok()?;
        let (bitmap, bits) = unsafe { platform_win::MemoryBitmap::dib32(target, width, height) }?;
        Some(Self {
            bitmap,
            bits,
            keys: [None; SLOTS],
            next: 0,
            drawing: Drawing::new(side),
        })
    }
    fn slot(&mut self, key: Key) -> Option<usize> {
        if let Some(index) = self.keys.iter().position(|v| *v == Some(key)) {
            return Some(index);
        }
        let drawing = &mut self.drawing;
        drawing.mask.fill(0);
        if !drawing.glyph(key.0) {
            return None;
        }
        let index = self.next;
        unsafe {
            // A queued AlphaBlend may still reference a slot being replaced.
            if self.keys[index].is_some() && GdiFlush() == 0 {
                return None;
            }
            let len = drawing.side * drawing.side;
            let bits = self.bits.add(index * len);
            drawing.resolve(key.1, key.2, std::slice::from_raw_parts_mut(bits, len));
        }
        self.keys[index] = Some(key);
        self.next = (index + 1) % SLOTS;
        Some(index)
    }
}

thread_local! {
    static ICONS: RefCell<Option<Atlas>>=const {RefCell::new(None)};
}

pub(super) fn paint(
    dc: HDC,
    rect: RECT,
    action: Action,
    color: u32,
    accent: u32,
    dpi: i32,
) -> bool {
    let swatch = match action {
        Action::Palette => accent,
        Action::Color(value) => value,
        _ => 0,
    };
    render(dc, rect, (Glyph::Command(action), color, swatch), dpi)
}

pub(in crate::surface) fn glyph(dc: HDC, rect: RECT, symbol: Glyph, color: u32, dpi: i32) -> bool {
    render(dc, rect, (symbol, colorref(color), 0), dpi)
}

fn render(dc: HDC, rect: RECT, key: Key, dpi: i32) -> bool {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    // Use the same 18 DIP size for every button. Adjacent hit boxes
    // can differ by one pixel at fractional scaling (e.g. 125%).
    let size = (DESIGN as i32 * dpi.clamp(48, 480) + 48) / 96;
    if width.min(height) < size || dc.is_null() {
        return false;
    }
    ICONS.with(|cache| {
        let Ok(mut cache) = cache.try_borrow_mut() else {
            return false;
        };
        if cache
            .as_ref()
            .is_none_or(|atlas| atlas.drawing.side != size as usize)
        {
            *cache = Atlas::new(dc, size as usize);
        }
        let Some(atlas) = cache.as_mut() else {
            return false;
        };
        let Some(slot) = atlas.slot(key) else {
            return false;
        };
        unsafe {
            AlphaBlend(
                dc,
                rect.left + (width - size) / 2,
                rect.top + (height - size) / 2,
                size,
                size,
                atlas.bitmap.dc(),
                0,
                slot as i32 * size,
                size,
                size,
                BLENDFUNCTION {
                    BlendOp: 0,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: 1,
                },
            ) != 0
        }
    })
}

#[test]
fn diagonal_bands_match_full_strokes_including_both_round_caps() {
    for side in [18, 23, 27, 31, 36, 90] {
        let mut d = Drawing::new(side);
        let step = 1. / (d.grid as f32 / DESIGN as f32);
        for (a, b, width) in [
            ((1, 1), (16, 16), 1.4),
            ((0, 17), (15, 6), 1.4),
            ((10, 15), (7, 1), 2.2),
            ((17, 8), (0, 5), 1.9),
            ((5, 8), (13, 2), 5.),
        ] {
            d.mask.fill(0);
            d.stroke(a, b, width, 1);
            let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
            for (i, &actual) in d.mask.iter().enumerate() {
                let x = (i % d.grid) as f32;
                let y = (i / d.grid) as f32;
                let u = (x + 0.5) * step - (a.0 as f32 + 0.5);
                let v = (y + 0.5) * step - (a.1 as f32 + 0.5);
                let t = ((u * dx + v * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                let r = width * 0.5;
                let inside = (u - t * dx).powi(2) + (v - t * dy).powi(2) <= r * r;
                assert_eq!(actual, u8::from(inside), "{side} {a:?} {b:?} at {x},{y}");
            }
        }
    }
}

#[test]
fn icon_pixels_keep_both_inks_and_transparent_samples_at_each_scale() {
    for side in [18, 23, 27, 30, 31, 36, 90] {
        let mut d = Drawing::new(side);
        let n = d.samples;
        let weight = |count: usize| ((255 * count + n * n / 2) / (n * n)) as u32;
        let mut expected = vec![0; side * side];
        for (i, pixel) in expected.iter_mut().enumerate() {
            let fg = i % (n * n + 1);
            let accent = (i / (n * n + 1) * 17) % (n * n - fg + 1);
            for j in 0..fg + accent {
                let y = (i / side) * n + j / n;
                let x = (i % side) * n + j % n;
                d.mask[y * d.grid + x] = if j < fg { 1 } else { 2 };
            }
            *pixel = weight(fg + accent) << 24 | weight(fg) << 16 | weight(accent);
        }
        let mut actual = vec![0; side * side];
        d.resolve(0x0000ff, 0xff0000, &mut actual);
        assert_eq!(actual, expected, "icon size {side}");
    }
}

//! Render at the exact size used for button hit testing. Only text is
//! supersampled. The final pass assigns premultiplied alpha.
use super::*;
use platform_win::toolbar_text;

// A top-down 32-bit DIB stores RGB literals as B, G, R, unused on Windows.
// Interpolate on each channel independently without allocating a larger image.
fn mix(bg: u32, fg: u32, coverage: f32) -> u32 {
    let a = (coverage.clamp(0., 1.) * 256. + 0.5) as u32;
    let pair = |mask: u32| (((fg & mask) * a + (bg & mask) * (256 - a)) >> 8) & mask;
    pair(0xff00ff) | pair(0x00ff00)
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: usize,
}

impl Canvas<'_> {
    // Straight spans are aligned to the pixel grid. Only evaluate coverage
    // around the four circular corners, using distances from pixel centers.
    fn rounded(&mut self, Area(l, t, r, b): Area, radius: i32, ink: u32) {
        let radius = radius.min((r - l) / 2).min((b - t) / 2).max(0);
        for y in t..b {
            let offset = y as usize * self.width;
            let row = &mut self.pixels[offset + l as usize..offset + r as usize];
            let dy = radius - (y - t).min(b - 1 - y);
            if dy <= 0 {
                row.fill(ink);
                continue;
            }
            let len = row.len();
            row[radius as usize..len - radius as usize].fill(ink);
            let dy = dy as f32 - 0.5;
            for x in 0..radius as usize {
                let dx = (radius as usize - x) as f32 - 0.5;
                let coverage = radius as f32 + 0.5 - (dx * dx + dy * dy).sqrt();
                for i in [x, len - 1 - x] {
                    row[i] = mix(row[i], ink, coverage);
                }
            }
        }
    }

    fn pill(&mut self, area: Area, radius: i32, border: i32, edge: u32, fill: u32) {
        if edge == fill {
            self.rounded(area, radius, fill);
            return;
        }
        self.rounded(area, radius, edge);
        let Area(l, t, r, b) = area;
        let inside = Area(l + border, t + border, r - border, b - border);
        self.rounded(inside, radius - border, fill);
    }

    fn icon(&mut self, action: Action, left: i32, top: i32, size: i32, ink: u32) {
        let scale = size as f32 / 16.;
        for y in 0..size {
            let start = (top + y) as usize * self.width + left as usize;
            for x in 0..size {
                let u = (x as f32 + 0.5) / scale;
                let v = (y as f32 + 0.5) / scale;
                let coverage = 0.5 - glyph(action, u, v) * scale;
                let pixel = &mut self.pixels[start + x as usize];
                *pixel = mix(*pixel, ink, coverage);
            }
        }
    }

    // Average the white-on-black glyph mask, never the button background.
    // One coverage value for all three channels keeps colored fringes out of
    // the layered window, including on light text over the accent color.
    fn label(
        &mut self,
        Area(l, t, r, b): Area,
        ink: u32,
        mask: &[u32],
        stride: usize,
        scale: usize,
    ) {
        for y in t..b {
            let start = y as usize * self.width;
            let row = &mut self.pixels[start + l as usize..start + r as usize];
            for (x, pixel) in row.iter_mut().enumerate() {
                let a = toolbar_text::coverage(mask, stride, scale, x, (y - t) as usize);
                if a != 0. {
                    *pixel = mix(*pixel, ink, a);
                }
            }
        }
    }

    fn alpha(&mut self, radius: usize) {
        platform_win::corners::premultiply(self.pixels, self.width, radius, None);
    }
}

// Signed distance to the ink in a 16-unit view box. Combining strokes before
// blending avoids seams and dark joints, including at fractional DPI scales.
fn glyph(action: Action, x: f32, y: f32) -> f32 {
    let stroke = |points: &[(f32, f32)]| {
        let mut nearest = f32::INFINITY;
        for pair in points.windows(2) {
            let (ax, ay) = pair[0];
            let (dx, dy) = (pair[1].0 - ax, pair[1].1 - ay);
            let (u, v) = (x - ax, y - ay);
            let t = ((u * dx + v * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
            let (sx, sy) = (u - t * dx, v - t * dy);
            nearest = nearest.min(sx * sx + sy * sy);
        }
        nearest.sqrt() - 0.56
    };
    let ring = |cx: f32, cy: f32, radius: f32| {
        let (u, v) = (x - cx, y - cy);
        ((u * u + v * v).sqrt() - radius).abs() - 0.56
    };
    let frame = |cx: f32, cy: f32, half: f32| {
        let (u, v) = ((x - cx).abs() - half + 1.5, (y - cy).abs() - half + 1.5);
        let d = (u.max(0.).powi(2) + v.max(0.).powi(2)).sqrt() + u.max(v).min(0.) - 1.5;
        d.abs() - 0.56
    };
    match action {
        Action::Copy | Action::Convert(_) => frame(10., 6., 5.5).min(stroke(&[
            (2.6, 4.5),
            (1.5, 4.5),
            (0.5, 5.5),
            (0.5, 14.5),
            (1.5, 15.5),
            (10.5, 15.5),
            (11.5, 14.5),
            (11.5, 13.4),
        ])),
        Action::Search => ring(6.5, 6.5, 6.).min(stroke(&[(11., 11.), (15., 15.)]) - 0.44),
        Action::Translate => stroke(&[(0.6, 3.), (10., 3.)])
            .min(stroke(&[(5., 0.6), (5., 3.)]))
            .min(stroke(&[(8., 3.), (7., 6.), (5., 9.), (1., 12.)]))
            .min(stroke(&[(2., 5.), (4., 8.), (7., 10.)]))
            .min(stroke(&[(8., 15.), (11., 6.), (12., 6.), (15., 15.)]))
            .min(stroke(&[(9., 12.), (14., 12.)])),
        Action::ImageTranslate => frame(8., 8., 7.).min(ring(5.5, 5.5, 1.4)).min(stroke(&[
            (1.5, 13.),
            (5., 9.),
            (8., 12.),
            (11., 7.),
            (15., 12.),
        ])),
        Action::Explain => {
            let bulb = ring(8., 6., 5.5).max(y - 9.8);
            bulb.min(stroke(&[
                (4., 9.7),
                (5., 11.),
                (5.5, 12.5),
                (10.5, 12.5),
                (11., 11.),
                (12., 9.7),
            ]))
            .min(stroke(&[(5.5, 14.), (10.5, 14.)]))
            .min(stroke(&[(6.5, 15.4), (9.5, 15.4)]))
        }
        Action::Custom(_) => {
            let star = |cx: f32, cy: f32, size: f32| {
                let (u, v) = ((x - cx).abs(), (y - cy).abs());
                (u.max(v) + 2. * u.min(v) - size) * 0.45
            };
            star(8., 11., 5.)
                .min(star(4., 4., 3.))
                .min(star(11., 2., 2.))
        }
        Action::Open => stroke(&[
            (8., 3.5),
            (1.5, 3.5),
            (0.5, 4.5),
            (0.5, 14.5),
            (1.5, 15.5),
            (11.5, 15.5),
            (12.5, 14.5),
            (12.5, 8.),
        ])
        .min(stroke(&[(10.5, 0.5), (15.5, 0.5), (15.5, 5.5)]))
        .min(stroke(&[(15.5, 0.5), (6.5, 9.5)])),
        Action::SingleLine => stroke(&[(1., 5.), (14., 5.), (14., 11.), (3., 11.)]).min(stroke(&[
            (6., 8.),
            (3., 11.),
            (6., 14.),
        ])),
        Action::Lookup => ring(8., 8., 7.5).min(stroke(&[(8., 3.), (8., 8.), (12., 10.)])),
        Action::Collect => frame(8., 8., 6.5)
            .min(stroke(&[(5., 8.), (11., 8.)]))
            .min(stroke(&[(8., 5.), (8., 11.)])),
        Action::Todo => ring(8., 8., 7.).min(stroke(&[(4., 8.), (7., 11.), (12., 5.5)])),
        Action::Close => f32::INFINITY,
    }
}

fn face(layout: Layout, value: i32) -> HFONT {
    let height = layout.px(13);
    unsafe {
        CreateFontW(
            -height * toolbar_text::scale(height),
            0,
            0,
            0,
            value,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            w!("Microsoft YaHei UI"),
        )
    }
}

const MAX_PREVIEW_DIP: i32 = 540;

// Measure with the same font and DPI used for painting. No action should
// receive unpreviewed trailing text merely because a line was too long.
pub(super) fn preview(layout: Layout, text: &str) -> Option<(Vec<String>, i32)> {
    let scale = toolbar_text::scale(layout.px(13));
    let limit =
        (layout.width() - layout.px(68)).clamp(layout.px(310), layout.px(MAX_PREVIEW_DIP)) * scale;
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let font = face(layout, FW_MEDIUM as i32);
        let old = SelectObject(dc, font);
        let result = (|| {
            if old.is_null() || font.is_null() {
                return None;
            }
            let mut lines = Vec::new();
            let mut widest = 0;
            for line in text.lines() {
                let units: Vec<u16> = line.encode_utf16().collect();
                let mut rest = units.as_slice();
                while !rest.is_empty() {
                    let mut n = 0;
                    let mut size = SIZE::default();
                    if lines.len() >= 12
                        || GetTextExtentExPointW(
                            dc,
                            rest.as_ptr(),
                            rest.len() as i32,
                            limit,
                            &mut n,
                            null_mut(),
                            &mut size,
                        ) == 0
                        || n <= 0
                    {
                        return None;
                    }
                    let mut n = n as usize;
                    if (0xd800..=0xdbff).contains(&rest[n - 1]) {
                        n -= 1;
                    }
                    if n == 0 {
                        return None;
                    }
                    let (row, next) = rest.split_at(n);
                    lines.push(String::from_utf16(row).ok()?);
                    widest = widest.max(size.cx.min(limit));
                    rest = next;
                }
            }
            (!lines.is_empty()).then_some((lines, (widest + scale - 1) / scale))
        })();
        if !old.is_null() {
            SelectObject(dc, old);
        }
        DeleteObject(font);
        DeleteDC(dc);
        result
    }
}

type Label = (Vec<u16>, Area, u32, HFONT, DRAW_TEXT_FORMAT);

// Reuse one small DIB across the frame. Rendering the whole toolbar at 4x
// would also multiply the cost of icons, margins and multi-row layouts.
fn draw_labels(canvas: &mut Canvas<'_>, labels: Vec<Label>, scale: i32) -> bool {
    let width = labels.iter().map(|(_, a, ..)| a.2 - a.0).max().unwrap_or(0) * scale;
    let height = labels.iter().map(|(_, a, ..)| a.3 - a.1).max().unwrap_or(0) * scale;
    let Some(mut mask) = toolbar_text::Mask::new(width, height) else {
        return false;
    };
    for (text, area, ink, font, flags) in labels {
        let w = (area.2 - area.0) * scale;
        let h = (area.3 - area.1) * scale;
        let Some(glyphs) = (unsafe { mask.draw(font, &text, flags, w, h) }) else {
            return false;
        };
        canvas.label(area, ink, glyphs.pixels(), width as usize, scale as usize);
    }
    true
}

fn paint(
    dc: HDC,
    canvas: &mut Canvas<'_>,
    view: View,
    theme: ToolbarTheme,
    damage: Option<Damage>,
) -> bool {
    let width = canvas.width as i32;
    let height = (canvas.pixels.len() / canvas.width) as i32;
    let px = |n| view.layout.px(n);
    let scale = toolbar_text::scale(px(13));
    let physical = |n: i32| (n + scale - 1) / scale;
    let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    let tones = theme.tones;
    let radius = if tones.high_contrast() {
        0
    } else {
        px(theme.radius).min(width / 2).min(height / 2)
    };
    let button_radius = if tones.high_contrast() {
        0
    } else {
        px(theme.button_radius)
    };
    let font = face(view.layout, FW_MEDIUM as i32);
    let emphasis = face(view.layout, FW_SEMIBOLD as i32);
    let old_font = unsafe { SelectObject(dc, font) };
    let mut labels = Vec::new();
    let drawn = if old_font.is_null() || font.is_null() || emphasis.is_null() {
        false
    } else {
        let border = px(1);
        if damage.is_none() {
            canvas.pixels.fill(tones.divider);
            canvas.rounded(
                Area(border, border, width - border, height - border),
                radius - border,
                tones.surface,
            );
        }
        if let Some(status) = view.status {
            let text = platform_win::wide(platform_win::locale::tr(status));
            let flags = DT_CENTER | DT_WORDBREAK;
            let available = width - px(6) * 2;
            let mut measure = RECT {
                right: available * scale,
                ..Default::default()
            };
            let h = unsafe {
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut measure,
                    flags | DT_NOPREFIX | DT_CALCRECT,
                )
            };
            // A status can replace a tall OCR preview. Size the mask to
            // the message itself and center it in the original frame.
            let w = physical(measure.right).min(available);
            let h = physical(h).min(height);
            let x = (width - w) / 2;
            let y = (height - h) / 2;
            labels.push((text, Area(x, y, x + w, y + h), tones.ink, font, flags));
        } else {
            if damage.is_none() && view.layout.preview_height() != 0 {
                let top = height - view.layout.preview_height();
                canvas.rounded(
                    Area(px(10), top, width - px(10), top + border),
                    0,
                    tones.divider,
                );
                let badge = Area(px(9), top + px(6), px(46), top + px(25));
                canvas.rounded(badge, button_radius.min(px(5)), tones.selected);
                labels.push((
                    platform_win::wide("OCR"),
                    badge,
                    tones.selected_ink,
                    emphasis,
                    DT_CENTER | single,
                ));
                PREVIEW.with_borrow(|lines| {
                    for (i, line) in lines.iter().enumerate() {
                        let y = top + px(6 + i as i32 * 19);
                        labels.push((
                            platform_win::wide(line),
                            Area(
                                px(53),
                                y,
                                (width - px(10)).min(px(53 + MAX_PREVIEW_DIP + 5)),
                                y + px(19),
                            ),
                            tones.ink,
                            font,
                            DT_LEFT | single,
                        ));
                    }
                });
            }
            let mut previous: Option<(Action, Area)> = None;
            for (action, area, label) in view.layout.conversions() {
                if let Some(patch) = damage {
                    if !patch.changed(action, view) {
                        continue;
                    }
                    canvas.rounded(area, 0, tones.surface);
                }
                let hover = view.hover == Some(action);
                let pressed = view.pressed.is_some_and(|p| p.action == action);
                let button = theme.button(false, true, hover, pressed, false);
                canvas.pill(area, button_radius, border, button.edge, button.fill);
                let top = (area.1 + area.3 - px(16)) / 2;
                canvas.icon(action, area.0 + px(9), top, px(16), button.ink);
                labels.push((
                    platform_win::wide(&label.text()),
                    Area(area.0 + px(30), area.1, area.2 - px(8), area.3),
                    button.ink,
                    font,
                    DT_CENTER | single,
                ));
            }
            for (action, area, text) in view.layout.buttons() {
                if let Some(patch) = damage {
                    if !patch.changed(action, view) {
                        continue;
                    }
                    canvas.rounded(area, 0, tones.surface);
                }
                let middle = (area.1 + area.3) / 2;
                if damage.is_none()
                    && let Some((before, rect)) = previous
                    && rect.1 == area.1
                    && action.separate_from(before)
                {
                    let x = (area.0 + rect.2 - border) / 2;
                    canvas.rounded(
                        Area(x, middle - px(8), x + border, middle + px(8)),
                        0,
                        tones.divider,
                    );
                }
                previous = Some((action, area));
                let hover = view.hover == Some(action);
                let primary = action == Action::Copy;
                let pressed = view.pressed.is_some_and(|p| p.action == action);
                let button = theme.button(primary, false, hover, pressed, false);
                if button.fill != tones.surface || button.edge != tones.surface {
                    canvas.pill(area, button_radius, border, button.edge, button.fill);
                }
                let ink = button.ink;
                let face = if primary { emphasis } else { font };
                let wide = platform_win::wide(text);
                let mut measured = SIZE::default();
                let available = area.2 - area.0 - px(42);
                let measured_ok = unsafe {
                    SelectObject(dc, face);
                    GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32 - 1, &mut measured)
                };
                let label_width = if measured_ok != 0 {
                    physical(measured.cx).clamp(0, available)
                } else {
                    available
                };
                let left = (area.0 + area.2 - px(22) - label_width) / 2;
                let top = (area.1 + area.3 - px(16)) / 2;
                canvas.icon(action, left, top, px(16), ink);
                // A custom label can consist solely of zero-width characters.
                // Keep its icon without making an empty mask fail the frame.
                if label_width == 0 {
                    continue;
                }
                let text_x = left + px(22);
                labels.push((
                    wide,
                    Area(text_x, area.1, text_x + label_width, area.3),
                    ink,
                    face,
                    DT_CENTER | single,
                ));
            }
        }
        labels.is_empty() || draw_labels(canvas, labels, scale)
    };
    unsafe {
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteObject(emphasis);
    }
    if drawn {
        if let Some(patch) = damage {
            let r = patch.bounds;
            for y in r.top..r.bottom {
                let at = y as usize * canvas.width;
                for p in &mut canvas.pixels[at + r.left as usize..at + r.right as usize] {
                    *p |= 0xff000000;
                }
            }
        } else {
            canvas.alpha(radius as usize);
        }
    }
    drawn
}

// One owned frame per shown toolbar. Selection and OCR text never enter a
// process-wide cache. Moving between two actions must not repaint the preview.
struct Frame {
    layer: platform_win::layered::Layer,
    view: View,
}

thread_local! {
    static CURRENT:std::cell::RefCell<Option<Frame>> = const {std::cell::RefCell::new(None)};
}

impl Frame {
    fn new(view: View, theme: ToolbarTheme) -> Option<Self> {
        view.layout.buttons().next()?;
        let layer = platform_win::layered::Layer::new(view.layout.width(), view.layout.height())?;
        let mut frame = Self { layer, view };
        frame.draw(view, theme, None).then_some(frame)
    }

    fn draw(&mut self, view: View, theme: ToolbarTheme, damage: Option<Damage>) -> bool {
        let dc = self.layer.dc();
        let Some(pixels) = self.layer.pixels() else {
            return false;
        };
        let mut canvas = Canvas {
            pixels,
            width: view.layout.width() as usize,
        };
        paint(dc, &mut canvas, view, theme, damage)
    }

    // Only update a retained frame from the same layout and activation.
    fn update(&mut self, view: View, theme: ToolbarTheme) -> Result<Option<RECT>, ()> {
        if view.layout != self.view.layout {
            return Err(());
        }
        let dirty = Damage::between(self.view, view, theme);
        if !self.draw(view, theme, dirty) {
            return Err(());
        }
        self.view = view;
        Ok(dirty.map(|d| d.bounds))
    }
}

#[derive(Clone, Copy)]
struct Damage {
    previous: View,
    bounds: RECT,
}

impl Damage {
    fn changed(&self, action: Action, next: View) -> bool {
        let state = |view: View| {
            (
                view.hover == Some(action),
                view.pressed.is_some_and(|p| p.action == action),
            )
        };
        state(self.previous) != state(next)
    }

    fn between(previous: View, next: View, theme: ToolbarTheme) -> Option<Self> {
        if previous.status.is_some() || next.status.is_some() {
            return None;
        }
        let layout = next.layout;
        let (w, h) = (layout.width(), layout.height());
        let mut dirty = Self {
            previous,
            bounds: RECT {
                left: w,
                top: h,
                right: 0,
                bottom: 0,
            },
        };
        let buttons = layout
            .buttons()
            .map(|(a, r, _)| (a, r))
            .chain(layout.conversions().map(|(a, r, _)| (a, r)));
        for (a, Area(l, t, r, b)) in buttons {
            if !dirty.changed(a, next) {
                continue;
            }
            dirty.bounds.left = dirty.bounds.left.min(l);
            dirty.bounds.top = dirty.bounds.top.min(t);
            dirty.bounds.right = dirty.bounds.right.max(r);
            dirty.bounds.bottom = dirty.bounds.bottom.max(b);
        }
        let r = dirty.bounds;
        let gap = r.left.min(w - r.right).min(r.top).min(h - r.bottom);
        let border = layout.px(1);
        let radius = layout.px(theme.radius);
        // The patch is opaque. A future tighter layout that touches the
        // outside border or a translucent corner needs full compositing.
        (r.left < r.right
            && r.top < r.bottom
            && gap >= border
            && 2 * (radius - gap).max(0).pow(2) <= (radius - border).max(0).pow(2))
        .then_some(dirty)
    }
}

pub(super) fn present(hwnd: HWND, view: View) -> bool {
    let theme = THEME.with(|theme| *theme);
    let Some(frame) = Frame::new(view, theme) else {
        return false;
    };
    if !unsafe { frame.layer.present(hwnd, None) } {
        return false;
    }
    CURRENT.set(Some(frame));
    true
}

pub(super) fn repaint(hwnd: HWND, view: View) -> bool {
    let theme = THEME.with(|theme| *theme);
    let ok = CURRENT.with(|slot| {
        let mut active = slot.try_borrow_mut().ok()?;
        let frame = active.as_mut()?;
        let dirty = frame.update(view, theme).ok()?;
        Some(unsafe { frame.layer.present(hwnd, dirty) })
    });
    ok.unwrap_or_else(|| present(hwnd, view))
}

pub(super) fn retire() {
    CURRENT.with_borrow_mut(|slot| {
        slot.take();
    });
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(pixels) = self.layer.pixels() {
            pixels.fill(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform_win::appearance::Tones;

    fn pixels(view: View, theme: ToolbarTheme) -> Vec<u32> {
        let mut frame = Frame::new(view, theme).unwrap();
        frame.layer.pixels().unwrap().to_vec()
    }

    #[test]
    fn label_averages_only_its_own_samples_over_the_existing_fill() {
        let bg = 0x155fb0;
        let ink = 0xffffff;
        let mut pixels = [bg; 8];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            width: 4,
        };
        // Two 2x2 samples per row and unused space left by a wider label.
        let mask = [
            [ink, ink, ink, 0, ink, ink],
            [ink, ink, ink, 0, ink, ink],
            [0, 0, 0, 0, ink, ink],
            [0, 0, ink, 0, ink, ink],
        ];
        canvas.label(Area(1, 0, 3, 2), ink, mask.as_flattened(), 6, 2);
        assert_eq!(pixels[..4], [bg, ink, mix(bg, ink, 0.5), bg]);
        assert_eq!(pixels[4..], [bg, bg, mix(bg, ink, 0.25), bg]);
    }

    #[test]
    fn compact_labels_at_150_percent_have_smooth_edges_without_color_fringes() {
        use std::collections::HashSet;
        for dark in [false, true] {
            let theme = ToolbarTheme::new(Tones::resolve(dark, 0x155fb0), 11, true);
            let layout = Layout::new(144, true).with_button_height(theme.side);
            let view = View {
                layout,
                hover: Some(Action::Translate),
                ..VIEW.get()
            };
            let frame = pixels(view, theme);
            assert_eq!(layout.height(), 63);
            for (action, area, _) in layout.buttons() {
                let button = theme.button(
                    action == Action::Copy,
                    false,
                    view.hover == Some(action),
                    false,
                    false,
                );
                // Exclude the icon, rounded corners and border. Only the
                // actual label should contribute intermediate colors here.
                let mut colors = HashSet::new();
                for y in area.1 + 5..area.3 - 5 {
                    for x in area.0 + layout.px(32)..area.2 - layout.px(6) {
                        colors.insert(frame[(y * layout.width() + x) as usize]);
                    }
                }
                let ramp: HashSet<_> = (0..=256)
                    .map(|i| 0xff000000 | mix(button.fill, button.ink, i as f32 / 256.))
                    .collect();
                assert!(colors.is_subset(&ramp), "{action:?}");
                assert!(colors.len() > 16, "{action:?}: {} shades", colors.len());
            }
        }
    }

    #[test]
    fn rounded_strip_and_buttons_share_themed_hit_rectangles() {
        for (dpi, dark, compact) in [(96, false, false), (120, true, true), (192, true, false)] {
            let tones = Tones::resolve(dark, 0x155fb0);
            let theme = ToolbarTheme::new(tones, 13, compact);
            let layout = Layout::new(dpi, true).with_button_height(theme.side);
            let px = |n| layout.px(n);
            let mut buttons = layout.buttons();
            let (_, copy, _) = buttons.next().unwrap();
            let (_, search, _) = buttons.next().unwrap();
            let (_, translate, _) = buttons.next().unwrap();
            assert_eq!(layout.height(), px(6 + theme.side) + px(6));
            assert_eq!(layout.hit(copy.0, copy.3 - 1), Some(Action::Copy));
            assert_eq!(layout.hit(copy.0, copy.3), None);
            let divider = (search.2 + translate.0 - px(1)) / 2;
            let middle = (copy.1 + copy.3) / 2;
            assert_eq!(layout.hit(divider, middle), None);
            for (hover, down, fill) in [
                (None, false, tones.surface),
                (Some(Action::Search), false, tones.hover),
                (Some(Action::Search), true, tones.pressed),
            ] {
                let view = View {
                    layout,
                    hover,
                    pressed: down.then_some(Choice {
                        action: Action::Search,
                        private: false,
                    }),
                    ..VIEW.get()
                };
                let frame = pixels(view, theme);
                let at = |x: i32| frame[(middle * layout.width() + x) as usize];
                assert_eq!(frame[0], 0);
                assert!(frame.iter().any(|p| (1..255).contains(&(p >> 24))));
                assert_eq!(at(0), 0xff000000 | tones.divider);
                assert_eq!(at(px(3)), 0xff000000 | tones.surface);
                assert_eq!(at(copy.0 + px(3)), 0xff000000 | tones.primary);
                assert_eq!(at(search.0 + px(3)), 0xff000000 | fill);
                assert_eq!(at(divider), 0xff000000 | tones.divider);
                assert_eq!(at(translate.0 + px(3)), 0xff000000 | tones.surface);
            }
        }
    }

    fn preview_sample(dpi: i32, compact: bool, conversions: bool) -> (View, ToolbarTheme) {
        let theme = ToolbarTheme::new(Tones::resolve(compact, 0x155fb0), 12, compact);
        let base = Layout::new(dpi, true).with_button_height(theme.side);
        let (lines, width) = preview(
            base,
            "合成样本 5 MiB\nThe next line is a synthetic OCR preview.",
        )
        .unwrap();
        let layout = base.with_preview(lines.len(), width);
        let layout = if conversions {
            converted_layout(
                layout,
                Area(-2560, 0, 0, 1600),
                Area(-1700, 700, -1580, 745),
                "5 MiB",
            )
            .unwrap()
            .0
        } else {
            layout
        };
        PREVIEW.set(lines);
        (
            View {
                layout,
                ..VIEW.get()
            },
            theme,
        )
    }

    #[test]
    fn partial_button_frames_equal_complete_ocr_and_conversion_frames() {
        for (dpi, compact) in [
            (96, false),
            (120, true),
            (144, false),
            (168, true),
            (192, false),
        ] {
            let (mut v, theme) = preview_sample(dpi, compact, true);
            let mut frame = Frame::new(v, theme).unwrap();
            let initial = frame.layer.pixels().unwrap().to_vec();
            let w = v.layout.width();
            let preview = (v.layout.height() - v.layout.preview_height()) * w;
            let actions: Vec<_> = v
                .layout
                .buttons()
                .map(|(a, _, _)| a)
                .chain(v.layout.conversions().map(|(a, _, _)| a))
                .collect();
            for action in actions {
                for down in [false, true, false] {
                    v.hover = Some(action);
                    v.pressed = down.then_some(Choice {
                        action,
                        private: false,
                    });
                    let dirty = frame.update(v, theme).unwrap().expect("a changed button");
                    assert!(dirty.bottom * w <= preview);
                    let actual = frame.layer.pixels().unwrap();
                    let all = pixels(v, theme);
                    assert!(
                        actual == all,
                        "{dpi} {down} first mismatch {:?}",
                        actual.iter().zip(&all).position(|(a, b)| a != b)
                    );
                    assert!(actual[preview as usize..] == initial[preview as usize..]);
                }
            }
            v.hover = None;
            assert!(frame.update(v, theme).unwrap().is_some());
            assert!(frame.layer.pixels().unwrap() == initial);
            v.status = Some("已收录到面板");
            assert!(frame.update(v, theme).unwrap().is_none());
            assert!(frame.layer.pixels().unwrap() == pixels(v, theme));
            PREVIEW.with_borrow_mut(Vec::clear);
        }
    }

    #[test]
    #[ignore = "Release memory bitmap timings, no desktop, selection hook or window"]
    fn selection_paint_times() {
        for dpi in [96, 144] {
            let (mut v, theme) = preview_sample(dpi, false, false);
            let mut kept = Frame::new(v, theme).unwrap();
            let mut times = [Vec::new(), Vec::new()];
            for i in 0..180 {
                v.hover = Some(if i % 2 == 0 {
                    Action::Copy
                } else {
                    Action::Search
                });
                for n in if i % 4 < 2 { [0, 1] } else { [1, 0] } {
                    let start = std::time::Instant::now();
                    if n == 0 {
                        // Same renderer and appearance, but allocate, render
                        // and release a full frame like the old hover path.
                        let mut frame = Frame::new(v, theme).unwrap();
                        std::hint::black_box(frame.layer.pixels().unwrap());
                        // The old transient DIB did not require the retained
                        // frame's final wipe. Keep disposal out of the timer.
                        if i >= 20 {
                            times[n].push(start.elapsed().as_nanos());
                        }
                    } else {
                        assert!(kept.update(v, theme).unwrap().is_some());
                        std::hint::black_box(kept.layer.pixels().unwrap());
                        if i >= 20 {
                            times[n].push(start.elapsed().as_nanos());
                        }
                    }
                }
            }
            assert!(kept.layer.pixels().unwrap() == pixels(v, theme));
            PREVIEW.with_borrow_mut(Vec::clear);
            for (name, values) in ["full", "buttons"].into_iter().zip(times.iter_mut()) {
                values.sort_unstable();
                println!(
                    "selection_us,{dpi},{name},{},{:.2},{:.2}",
                    values.len(),
                    values[79] as f64 / 1000.,
                    values[151] as f64 / 1000.
                );
            }
        }
    }

    #[test]
    fn conversions_paint_clickable_values_with_ocr_and_honor_private_release() {
        let work = Area(-1800, 0, 0, 1080);
        let source = Area(-900, 520, -780, 560);
        for (dpi, dark) in [(96, false), (144, true), (192, false)] {
            let tones = Tones::resolve(dark, 0x7357bf);
            let theme = ToolbarTheme::new(tones, 10, true);
            let base = Layout::new(dpi, true).with_button_height(theme.side);
            let (lines, width) = preview(base, "5 MiB").unwrap();
            let base = base.with_preview(lines.len(), width);
            let (layout, area) = converted_layout(base, work, source, "5 MiB").unwrap();
            assert!(work.contains(area));
            assert!(converted_layout(base, work, source, "5 Mb").is_none());
            PREVIEW.set(lines);
            let frame = pixels(
                View {
                    layout,
                    ..VIEW.get()
                },
                theme,
            );
            PREVIEW.with_borrow_mut(Vec::clear);
            for (action, rect, label) in layout.conversions() {
                let hit = layout.hit((rect.0 + rect.2) / 2, (rect.1 + rect.3) / 2);
                let choice = Choice {
                    action,
                    private: true,
                };
                assert!(choice.released(hit, true) == Some(choice));
                assert!(choice.released(hit, false) == Some(Choice::CANCEL));
                assert!(choice.released(Some(Action::Copy), true).is_none());
                assert_eq!(action.text("5 MiB"), Some(label.text()));
                let y = (rect.1 + rect.3) / 2;
                let sample = frame[(y * layout.width() + rect.0 + layout.px(4)) as usize];
                assert_eq!(sample, 0xff000000 | tones.selected);
            }
        }
    }

    #[test]
    fn ocr_and_feedback_use_the_same_surface_as_the_actions() {
        let tones = Tones::resolve(false, 0x7357bf);
        let theme = ToolbarTheme::new(tones, 0, false);
        let layout = Layout::new(120, true).with_button_height(theme.side);
        let (lines, width) = preview(layout, "验收样例 · Sample 123").unwrap();
        let extended = layout.with_preview(lines.len(), width);
        PREVIEW.set(lines);
        let view = View {
            layout: extended,
            ..VIEW.get()
        };
        let frame = pixels(view, theme);
        PREVIEW.with_borrow_mut(Vec::clear);
        assert_eq!(frame[0], 0xff000000 | tones.divider);
        let start = (layout.height() * extended.width()) as usize;
        assert!(frame[start..].contains(&(0xff000000 | tones.selected)));
        assert!(frame[start..].contains(&(0xff000000 | tones.ink)));
        let status = pixels(
            View {
                status: Some("已收录到面板"),
                ..view
            },
            theme,
        );
        assert!(status.contains(&(0xff000000 | tones.ink)));
        assert!(!status.contains(&(0xff000000 | tones.primary)));
    }
}

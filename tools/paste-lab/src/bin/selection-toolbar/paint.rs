//! Render at the exact size used for button hit testing. GDI draws grayscale
//! text into the color buffer. Only the final pass assigns premultiplied alpha.
use super::*;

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

    fn alpha(&mut self, radius: usize) {
        let height = self.pixels.len() / self.width;
        // GDI text operations may have cleared the high byte.
        for pixel in &mut *self.pixels {
            *pixel |= 0xff000000;
        }
        for y in 0..radius {
            let dy = (radius - y) as f32 - 0.5;
            for x in 0..radius {
                let dx = (radius - x) as f32 - 0.5;
                let opacity = (radius as f32 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                let a = (opacity * 255. + 0.5) as u32;
                if a == 255 {
                    break;
                }
                for row in [y, height - 1 - y] {
                    for col in [x, self.width - 1 - x] {
                        let pixel = &mut self.pixels[row * self.width + col];
                        *pixel = (a << 24) | mix(0, *pixel, opacity);
                    }
                }
            }
        }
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
        Action::Copy => frame(10., 6., 5.5).min(stroke(&[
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
        Action::ImageTranslate => frame(8., 8., 7.)
            .min(ring(5.5, 5.5, 1.4))
            .min(stroke(&[(1.5, 13.), (5., 9.), (8., 12.), (11., 7.), (15., 12.)])),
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
        Action::Close => f32::INFINITY,
    }
}

fn face(layout: Layout, value: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -layout.px(12),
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

// Measure with the same font and DPI used for painting. No action should
// receive unpreviewed trailing text merely because a line was too long.
pub(super) fn preview(layout: Layout, text: &str) -> Option<(Vec<String>, i32)> {
    let limit = (layout.width() - layout.px(68)).clamp(layout.px(310), layout.px(540));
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
            (!lines.is_empty()).then_some((lines, widest))
        })();
        if !old.is_null() {
            SelectObject(dc, old);
        }
        DeleteObject(font);
        DeleteDC(dc);
        result
    }
}

// SAFETY: bits must point to the entire top-down 32-bit DIB selected in dc.
unsafe fn paint(dc: HDC, bits: *mut u32, width: i32, height: i32, view: View) -> bool {
    let px = |n| view.layout.px(n);
    let radius = px(18).min(width / 2).min(height / 2);
    let font = face(view.layout, FW_MEDIUM as i32);
    let emphasis = face(view.layout, FW_SEMIBOLD as i32);
    let old_font = unsafe { SelectObject(dc, font) };
    let len = width as usize * height as usize;
    let mut labels = Vec::new();
    {
        let mut canvas = Canvas {
            pixels: unsafe { std::slice::from_raw_parts_mut(bits, len) },
            width: width as usize,
        };
        let border = px(1);
        canvas.pixels.fill(0x536075);
        canvas.rounded(
            Area(border, border, width - border, height - border),
            radius - border,
            0x202632,
        );
        canvas.rounded(Area(px(13), border, width - px(13), px(2)), 0, 0x3b4555);
        if let Some(status) = view.status {
            labels.push((
                platform_win::wide(platform_win::locale::tr(status)),
                Area(px(5), 0, width - px(5), height),
                0xf3f6fb_u32,
                font,
                DT_CENTER,
            ));
        } else {
            canvas.rounded(Area(px(6), px(14), px(18), px(26)), px(4), 0x304946);
            canvas.rounded(Area(px(9), px(17), px(15), px(23)), px(2), 0x79dfd0);
            if view.layout.preview_height() != 0 {
                let top = height - view.layout.preview_height();
                canvas.rounded(Area(px(14), top, width - px(14), top + border), 0, 0x3b4555);
                labels.push((
                    platform_win::wide("OCR"),
                    Area(px(10), top + px(3), px(46), top + px(22)),
                    0x79dfd0,
                    emphasis,
                    DT_CENTER,
                ));
                PREVIEW.with_borrow(|lines| {
                    for (i, line) in lines.iter().enumerate() {
                        let y = top + px(3 + i as i32 * 19);
                        labels.push((
                            platform_win::wide(line),
                            Area(px(51), y, width - px(12), y + px(19)),
                            0xe0e9f6,
                            font,
                            DT_LEFT,
                        ));
                    }
                });
            }
            let mut previous = None;
            for (action, area, text) in view.layout.buttons() {
                let middle = (area.1 + area.3) / 2;
                if previous == Some(area.1) {
                    let x = area.0 - px(6);
                    canvas.rounded(
                        Area(x, middle - px(8), x + border, middle + px(8)),
                        0,
                        0x465060,
                    );
                }
                previous = Some(area.1);
                let hover = view.hover == Some(action);
                let primary = action == Action::Copy;
                let pressed = view.pressed.is_some_and(|p| p.action == action);
                let fill = match (primary, hover, pressed) {
                    (true, true, true) => 0x58b2ab,
                    (true, true, false) => 0x9eece1,
                    (true, _, _) => 0x79dfd0,
                    (false, true, true) => 0x49566a,
                    (false, true, false) => 0x394559,
                    _ => 0x2a323f,
                };
                let edge = if hover && !primary { 0x556379 } else { fill };
                canvas.pill(area, px(10), border, edge, fill);
                let ink = if primary { 0x102832 } else { 0xf3f6fb };
                let face = if primary { emphasis } else { font };
                let wide = platform_win::wide(text);
                let mut measured = SIZE::default();
                let available = area.2 - area.0 - px(42);
                let measured_ok = unsafe {
                    SelectObject(dc, face);
                    GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32 - 1, &mut measured)
                };
                let label_width = if measured_ok != 0 {
                    measured.cx.clamp(0, available)
                } else {
                    available
                };
                let left = (area.0 + area.2 - px(20) - label_width) / 2;
                let top = (area.1 + area.3 - px(15)) / 2;
                canvas.icon(action, left, top, px(15), ink);
                let text_x = left + px(20);
                labels.push((
                    wide,
                    Area(text_x, area.1, text_x + label_width, area.3),
                    ink,
                    face,
                    DT_CENTER,
                ));
            }
        }
    }

    // Do not access DIB memory while GDI has pending text writes. Grayscale
    // antialiasing avoids subpixel color fringes on a composited surface.
    unsafe {
        SetBkMode(dc, TRANSPARENT as _);
        for (text, Area(left, top, right, bottom), ink, face, align) in labels {
            let mut rect = RECT {
                left,
                top,
                right,
                bottom,
            };
            SelectObject(dc, face);
            SetTextColor(dc, ink.swap_bytes() >> 8);
            let mut flags = DT_NOPREFIX | align;
            if bottom - top > px(42) {
                flags |= DT_WORDBREAK;
                let mut measure = rect;
                let h = DrawTextW(dc, text.as_ptr(), -1, &mut measure, flags | DT_CALCRECT);
                rect.top += (bottom - top - h).max(0) / 2;
            } else {
                flags |= DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
            }
            DrawTextW(dc, text.as_ptr(), -1, &mut rect, flags);
        }
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteObject(emphasis);
        if GdiFlush() == 0 {
            return false;
        }
        Canvas {
            pixels: std::slice::from_raw_parts_mut(bits, len),
            width: width as usize,
        }
        .alpha(radius as usize);
    }
    true
}

pub(super) fn present(hwnd: HWND, view: View) -> bool {
    let width = view.layout.width();
    let height = view.layout.height();
    // Allow the LED and header only with a real button row. Bound the
    // temporary bitmap even with a long custom list on a high-DPI display.
    if width < view.layout.px(30)
        || height < view.layout.px(35)
        || i64::from(width) * i64::from(height) > 8 * 1024 * 1024
    {
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let previous = if bitmap.is_null() {
            null_mut()
        } else {
            SelectObject(dc, bitmap)
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 245,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let drawn = !previous.is_null()
            && !bits.is_null()
            && paint(dc, bits.cast(), width, height, view)
            && UpdateLayeredWindow(
                hwnd,
                null_mut(),
                null(),
                &SIZE {
                    cx: width,
                    cy: height,
                },
                dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        drawn
    }
}

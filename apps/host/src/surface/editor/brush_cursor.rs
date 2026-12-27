//! Native pointers only. A hovering brush never touches the image or its undo stack.
use super::*;

// CreateIconIndirect takes straight BGRA. Premultiplying here would darken
// the highlighter a second time when Windows composites the cursor.
type Pixel = [u8; 4];
const CLEAR: Pixel = [0; 4];
const DARK: Pixel = [31, 25, 22, 255];
const WHITE: Pixel = [255; 4];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Tip {
    diameter: i32,
    ink: Pixel,
    ring: i32,
    guides: i32,
}

pub(super) struct Cursor {
    tip: Tip,
    handle: HCURSOR,
}

impl Tip {
    fn new(tool: Tool, style: Style, drawing: bool, source: Area, view: Area) -> Option<Self> {
        // GDI draws in source pixels. Reopened pins and history images can be
        // displayed at a different scale, independent of the monitor DPI.
        let width = style.thickness(tool);
        let (src, dst) = if source.w >= source.h {
            (source.w, view.w)
        } else {
            (source.h, view.h)
        };
        if src <= 0 || dst <= 0 {
            return None;
        }
        let diameter =
            ((i64::from(width) * i64::from(dst) + i64::from(src / 2)) / i64::from(src)).max(1);
        // Covers 5x DPI at 3x pin zoom, with a hard allocation bound.
        if diameter > 768 {
            return None;
        }
        let diameter = diameter as i32;
        let small = diameter <= style.scaled(4);
        let alpha = match tool {
            Tool::Pen => 255,
            Tool::Highlight if !drawing => (u16::from(style.alpha) * 255 + 50) / 100,
            // The draft already paints its own tint under the pointer.
            Tool::Highlight | Tool::Mosaic => 0,
            _ => return None,
        };
        let [r, g, b, _] = style.color.to_le_bytes();
        Some(Self {
            diameter,
            ink: if alpha == 0 {
                CLEAR
            } else {
                [b, g, r, alpha as u8]
            },
            ring: if tool == Tool::Pen && !small {
                style.scaled(2)
            } else {
                0
            },
            guides: if small { style.scaled(7) } else { 0 },
        })
    }

    fn side(self) -> i32 {
        self.diameter.max(self.guides * 2 + self.diameter % 2) + 6
    }

    fn pixel(self, x: f32, y: f32) -> Pixel {
        // A one-pixel transition at each boundary keeps thin rings smooth.
        fn edge(inside: Pixel, outside: Pixel, distance: f32) -> Pixel {
            if distance <= -0.5 {
                return inside;
            }
            if distance >= 0.5 {
                return outside;
            }
            let a = f32::from(inside[3]) * (0.5 - distance);
            let b = f32::from(outside[3]) * (0.5 + distance);
            let alpha = a + b;
            if alpha < 0.5 {
                return CLEAR;
            }
            let channel = |i: usize| {
                ((f32::from(inside[i]) * a + f32::from(outside[i]) * b) / alpha + 0.5) as u8
            };
            [channel(0), channel(1), channel(2), (alpha + 0.5) as u8]
        }
        let radius = (x * x + y * y).sqrt();
        let d = radius - self.diameter as f32 * 0.5;
        if self.guides > 0 {
            // Short side arcs help locate a fine tip without enlarging its ink.
            let guide = self.guides as f32;
            let arc = (radius - guide).abs().max(y.abs() - guide * 0.52);
            if arc < 2.0 {
                return edge(edge(DARK, WHITE, arc - 0.5), CLEAR, arc - 1.5);
            }
        }
        if d >= 2.5 {
            return CLEAR;
        }
        let ink = if self.ring > 0 {
            edge(CLEAR, self.ink, d + self.ring as f32)
        } else {
            self.ink
        };
        let outlined = edge(edge(ink, WHITE, d), DARK, d - 1.0);
        edge(outlined, CLEAR, d - 2.0)
    }

    fn create(self) -> HCURSOR {
        let side = self.side();
        let center = side / 2;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = null_mut();
            let color =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if color.is_null() {
                return null_mut();
            }
            if bits.is_null() {
                DeleteObject(color);
                return null_mut();
            }
            let n = side as usize;
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<Pixel>(), n * n);
            let stride = n.div_ceil(16) * 2;
            let mut and_mask = vec![0u8; stride * n];
            let offset = |v: usize| v as f32 + 0.5 - side as f32 * 0.5;
            for (y, row) in pixels.chunks_exact_mut(n).enumerate() {
                for (x, pixel) in row.iter_mut().enumerate() {
                    *pixel = self.pixel(offset(x), offset(y));
                    if pixel[3] == 0 {
                        and_mask[y * stride + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            let mask = CreateBitmap(side, side, 1, 1, and_mask.as_ptr().cast());
            if mask.is_null() {
                DeleteObject(color);
                return null_mut();
            }
            let handle = CreateIconIndirect(&ICONINFO {
                fIcon: 0,
                xHotspot: center as u32,
                yHotspot: center as u32,
                hbmMask: mask,
                hbmColor: color,
            });
            DeleteObject(mask);
            DeleteObject(color);
            handle
        }
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        unsafe {
            if GetCursor() == self.handle {
                SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            }
            DestroyCursor(self.handle);
        }
    }
}

impl Canvas {
    pub(in crate::surface) fn brush_cursor(&self, (x, y): Pt, ctrl: bool) -> Option<HCURSOR> {
        let e = &self.editor;
        if !e.tool.brush() || e.sampling.is_some() || !self.pass.interactive() {
            return None;
        }
        let view = self.image_view();
        let style = if let Some(draft) = &e.draft {
            draft.style
        } else {
            if ctrl
                || e.busy()
                || !(view.x..view.x + view.w).contains(&x)
                || !(view.y..view.y + view.h).contains(&y)
            {
                return None;
            }
            e.drawing_style()
        };
        let tip = Tip::new(e.tool, style, e.draft.is_some(), self.selection, view)?;
        // Keep the last two pointers so highlighter press/release never
        // needs to replace the active cursor or allocate on every stroke.
        let mut slots = e.brush_cursors.try_borrow_mut().ok()?;
        if let Some(index) = slots
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.tip == tip))
        {
            slots.swap(0, index);
        } else {
            // Cache a failed allocation too. Do not retry for every mouse move.
            let handle = tip.create();
            slots.swap(0, 1);
            slots[0] = Some(Cursor { tip, handle });
        }
        let handle = slots[0].as_ref()?.handle;
        (!handle.is_null()).then_some(handle)
    }
}

#[test]
fn tip_matches_stroke_dpi_and_image_scale() {
    let src = Area {
        w: 400,
        h: 200,
        ..Area::default()
    };
    let half = Area {
        w: 200,
        h: 100,
        ..src
    };
    for (tool, normal, scaled) in [
        (Tool::Pen, [2, 4, 8], [3, 5, 10]),
        (Tool::Highlight, [14, 16, 32], [14, 20, 40]),
        (Tool::Mosaic, [18, 24, 48], [18, 30, 60]),
    ] {
        for (i, width) in [2, 4, 8].into_iter().enumerate() {
            let mut style = Style {
                width,
                ..Style::default()
            };
            let tip = Tip::new(tool, style, false, src, src).unwrap();
            assert_eq!(tip.diameter, normal[i]);
            assert_eq!(
                tip.pixel(0., 0.),
                match tool {
                    Tool::Pen if width <= 4 => [48, 59, 255, 255],
                    Tool::Highlight => [48, 59, 255, 71],
                    _ => CLEAR,
                }
            );
            let r = tip.diameter as f32 / 2.;
            assert_eq!(tip.pixel(0., r + 0.5), WHITE);
            assert_eq!(tip.pixel(0., r + 1.5), DARK);
            assert_eq!(tip.pixel(0., r + 2.5), CLEAR);
            if tool == Tool::Pen && width == 8 {
                assert_eq!(tip.pixel(0., r - 1.), tip.ink);
            }
            style.dpi = 120;
            assert_eq!(
                Tip::new(tool, style, false, src, src).unwrap().diameter,
                scaled[i]
            );
            assert_eq!(
                Tip::new(tool, style, false, src, half).unwrap().diameter,
                (scaled[i] + 1) / 2
            );
        }
    }
}

#[test]
fn native_tip_keeps_physical_dimensions() {
    let a = Area {
        w: 240,
        h: 120,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(a, BitmapSource::Fill(0)).unwrap();
    c.selection = a;
    c.editing = true;
    // Include odd pixel widths at 125% and a large mosaic brush at 200%.
    for (dpi, tool, width, expected) in [
        (120, Tool::Pen, 2, 25),
        (120, Tool::Pen, 4, 25),
        (120, Tool::Pen, 8, 16),
        (192, Tool::Mosaic, 8, 102),
    ] {
        c.editor.strip_dpi = dpi;
        c.editor.tool = tool;
        c.editor.style.width = width;
        let cursor = c.brush_cursor((90, 50), false).unwrap();
        let mut info = ICONINFO::default();
        let mut bmp = BITMAP::default();
        unsafe {
            assert_ne!(GetIconInfo(cursor, &mut info), 0);
            GetObjectW(
                info.hbmColor,
                size_of::<BITMAP>() as i32,
                (&raw mut bmp).cast(),
            );
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
        }
        assert_eq!((bmp.bmWidth, bmp.bmHeight), (expected, expected));
        assert_eq!(info.xHotspot, expected as u32 / 2);
        assert_eq!(info.yHotspot, info.xHotspot);
    }
}

#[test]
fn native_tip_is_centered_cached_and_excluded_from_output() {
    // No visible window, system cursor replacement or desktop capture.
    let a = Area {
        w: 144,
        h: 96,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(a, BitmapSource::Fill(255)).unwrap();
    c.editing = true;
    c.selection = a;
    c.editor.tool = Tool::Highlight;
    c.editor.style.color = 0x00ccff;
    let p = (55, 42);
    let cursor = |c: &Canvas| c.brush_cursor(p, false).unwrap();
    let pixels = |c: &Canvas| {
        dib::Packed::render(c)
            .unwrap()
            .inspect(|v| v.to_vec())
            .unwrap()
    };
    let before = pixels(&c);
    let hover = cursor(&c);
    assert_eq!(c.brush_cursor((0, 0), false), Some(hover));
    assert!(c.brush_cursor((a.w, 0), false).is_none());
    assert!(c.brush_cursor(p, true).is_none());
    c.editor.sampling = Some(Default::default());
    assert!(c.brush_cursor(p, false).is_none());
    c.editor.sampling = None;
    let dest = Canvas::allocate_dib(a, BitmapSource::Fill(0)).unwrap();
    c.editor.begin(p);
    let drawing = cursor(&c);
    assert_ne!(hover, drawing);
    c.editor.extend((85, 42), false);
    assert!(c.editor.paint_from(dest.dc, c.dc, a, false));
    let tint = unsafe { GetPixel(dest.dc, 70, 42) };
    assert_ne!(tint, 0);
    c.editor.cancel();
    assert_eq!(cursor(&c), hover);
    assert!(pixels(&c) == before);
    unsafe {
        for (handle, center) in [(hover, tint), (drawing, 0)] {
            let mut info = ICONINFO::default();
            assert_ne!(GetIconInfo(handle, &mut info), 0);
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            assert_eq!(info.fIcon, 0);
            assert_eq!((info.xHotspot, info.yHotspot), (11, 11));
            assert_ne!(PatBlt(dest.dc, 0, 0, a.w, a.h, BLACKNESS), 0);
            assert_ne!(
                DrawIconEx(dest.dc, 0, 0, handle, 0, 0, 0, null_mut(), DI_NORMAL),
                0
            );
            let pixel = GetPixel(dest.dc, 11, 11);
            for (got, want) in pixel.to_le_bytes().into_iter().zip(center.to_le_bytes()) {
                assert!(
                    got.abs_diff(want) <= 1,
                    "cursor {pixel:x}, expected {center:x}"
                );
            }
        }
        c.editor.tool = Tool::Mosaic;
        c.editor.style.width = 8;
        let mosaic = cursor(&c);
        assert_ne!(mosaic, hover);
        c.editor.tool = Tool::Arrow;
        assert!(c.brush_cursor(p, false).is_none());
        drop(c);
        for handle in [hover, drawing, mosaic] {
            assert_eq!(GetIconInfo(handle, &mut ICONINFO::default()), 0);
        }
    }
}

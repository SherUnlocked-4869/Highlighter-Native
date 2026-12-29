//! Native chrome only. Never change the font used to measure or export
//! an annotation, or assume the clipped destination is the source bitmap.
use super::*;
use platform_win::toolbar_text::{Mask, scale};

pub(super) const CENTER: DRAW_TEXT_FORMAT = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
const CACHE_PIXELS: i64 = 256 * 1024;

thread_local! {
    // Reuse one small surface for hover and drag repaints. Large multiline
    // hints get a temporary mask instead of increasing idle memory use.
    static SCRATCH: RefCell<Option<Mask>> = const { RefCell::new(None) };
    // Menu headings and normal rows alternate during a single repaint.
    static FONTS: RefCell<[Option<ToolbarFont>; 2]> = const { RefCell::new([None, None]) };
}

pub(crate) struct Text {
    dc: HDC,
    height: i32,
    scale: i32,
    bold: bool,
}

impl Text {
    pub(crate) fn new(dc: HDC, height: i32) -> Self {
        let scale = scale(height);
        Self {
            dc,
            height: height * scale,
            scale,
            bold: false,
        }
    }

    pub(super) fn heading(mut self) -> Self {
        self.bold = true;
        self
    }

    fn font(&self) -> Option<HFONT> {
        FONTS.with_borrow_mut(|fonts| {
            let cache = &mut fonts[usize::from(self.bold)];
            if cache.as_ref().is_none_or(|f| f.0 != self.height) {
                let font = labels::font(self.height, self.bold);
                if font.is_null() {
                    return None;
                }
                *cache = Some(ToolbarFont(self.height, font));
            }
            cache.as_ref().map(|f| f.1)
        })
    }

    // Use the same outline size for measuring and painting variable-width
    // tips. Round outwards so a fractional advance cannot clip the last glyph.
    pub(crate) fn measure(&self, label: &[u16]) -> Option<SIZE> {
        let count = i32::try_from(label.strip_suffix(&[0]).unwrap_or(label).len()).ok()?;
        let mut size = SIZE::default();
        unsafe {
            let old = self
                .font()
                .map_or(null_mut(), |font| SelectObject(self.dc, font));
            let scale = if old.is_null() { 1 } else { self.scale };
            let ok = GetTextExtentPoint32W(self.dc, label.as_ptr(), count, &mut size);
            if !old.is_null() {
                SelectObject(self.dc, old);
            }
            (ok != 0).then_some(SIZE {
                cx: (size.cx + scale - 1) / scale,
                cy: (size.cy + scale - 1) / scale,
            })
        }
    }

    pub(crate) fn draw(&self, mut r: RECT, label: &[u16], ink: u32, flags: DRAW_TEXT_FORMAT) {
        if unsafe { RectVisible(self.dc, &r) } == 0 {
            return;
        }
        let original = r;
        // The search field and command rows can be several hundred pixels
        // wider than their text. Only trim the unused end of left-aligned,
        // single-line masks. Keep a full em for overhangs and fallbacks.
        let em = self.height / self.scale;
        if flags & DT_SINGLELINE != 0
            && flags & (DT_CENTER | DT_RIGHT | DT_RTLREADING | DT_EXPANDTABS) == 0
            && r.right - r.left > 5 * em
            && let Some(size) = self.measure(label)
        {
            r.right = r.right.min(r.left + size.cx + em);
        }
        let w = (r.right - r.left) * self.scale;
        let h = (r.bottom - r.top) * self.scale;
        let paint = |mask: &mut Mask| {
            let Some(font) = self.font() else {
                return false;
            };
            unsafe {
                mask.draw(font, label, flags, w, h)
                    .is_some_and(|glyphs| glyphs.blend(self.dc, r, ink, self.scale))
            }
        };
        let ok = if i64::from(w) * i64::from(h) > CACHE_PIXELS {
            Mask::new(w, h).as_mut().is_some_and(paint)
        } else {
            SCRATCH.with_borrow_mut(|cache| {
                let (cw, ch) = cache.as_ref().map_or((0, 0), Mask::size);
                if w > cw || h > ch {
                    // Avoid reallocating when alternating between a tall
                    // caption and a wide, shorter history toggle.
                    let (nw, nh) = (w.max(cw), h.max(ch));
                    *cache = if i64::from(nw) * i64::from(nh) <= CACHE_PIXELS {
                        Mask::new(nw, nh)
                    } else {
                        Mask::new(w, h)
                    };
                }
                cache.as_mut().is_some_and(paint)
            })
        };
        if !ok {
            // Keep the normal-size font on the destination for GDI fallback.
            unsafe {
                r = original;
                SetTextColor(self.dc, colorref(ink));
                let label = label.strip_suffix(&[0]).unwrap_or(label);
                let flags = (flags | DT_NOPREFIX) & !DT_MODIFYSTRING;
                DrawTextW(self.dc, label.as_ptr(), label.len() as i32, &mut r, flags);
            }
        }
    }
}

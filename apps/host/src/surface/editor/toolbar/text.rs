//! Native chrome only. Never change the font used to measure or export
//! an annotation, or assume the clipped destination is the source bitmap.
use super::*;
use platform_win::toolbar_text::{Mask, scale};

pub(super) const CENTER: DRAW_TEXT_FORMAT = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
const CACHE_PIXELS: i64 = 256 * 1024;

pub(super) enum Caption {
    History,
    Copy,
}

#[derive(PartialEq, Eq)]
struct Label {
    text: &'static str,
    ink: u32,
    width: i32,
    height: i32,
    font: i32,
    scale: i32,
    bold: bool,
}

type CaptionTile = (Label, platform_win::MemoryBitmap);

thread_local! {
    // Reuse one small surface for hover and drag repaints. Large multiline
    // hints get a temporary mask instead of increasing idle memory use.
    static SCRATCH: RefCell<Option<Mask>> = const { RefCell::new(None) };
    // A single bar can alternate title, detail, command and symbol sizes
    // several times per frame. Keep a bounded cache for each weight.
    static FONTS: RefCell<[[Option<ToolbarFont>; 4]; 2]> =
        const { RefCell::new([const { [const { None }; 4] }; 2]) };
    static CAPTIONS: RefCell<[Option<CaptionTile>; 2]> = const { RefCell::new([None, None]) };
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

    pub(crate) fn heading(mut self) -> Self {
        self.bold = true;
        self
    }

    fn font(&self) -> Option<HFONT> {
        FONTS.with_borrow_mut(|fonts| {
            let cache = &mut fonts[usize::from(self.bold)];
            if let Some(font) = cache.iter().flatten().find(|f| f.0 == self.height) {
                return Some(font.1);
            }
            let font = labels::font(self.height, self.bold);
            if font.is_null() {
                return None;
            }
            cache.rotate_right(1);
            cache[0] = Some(ToolbarFont(self.height, font));
            Some(font)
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
        if !self.mask(r, label, ink, flags) {
            // Keep the normal-size font on the destination for GDI fallback.
            unsafe {
                SetTextColor(self.dc, colorref(ink));
                let label = label.strip_suffix(&[0]).unwrap_or(label);
                let flags = (flags | DT_NOPREFIX) & !DT_MODIFYSTRING;
                DrawTextW(self.dc, label.as_ptr(), label.len() as i32, &mut r, flags);
            }
        }
    }

    fn mask(&self, mut r: RECT, label: &[u16], ink: u32, flags: DRAW_TEXT_FORMAT) -> bool {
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
        if i64::from(w) * i64::from(h) > CACHE_PIXELS {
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
        }
    }

    // Only localized static captions, never search, selection or image data.
    // Cache at display resolution, at most 128 KiB per caption.
    pub(super) fn caption(&self, kind: Caption, r: RECT, text: &'static str, ink: u32) {
        if unsafe { RectVisible(self.dc, &r) } == 0 {
            return;
        }
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let label = Label {
            text,
            ink,
            width,
            height,
            font: self.height,
            scale: self.scale,
            bold: self.bold,
        };
        let painted = CAPTIONS.with_borrow_mut(|cache| {
            if i64::from(width) * i64::from(height) > 32768 {
                return None;
            }
            let slot = &mut cache[kind as usize];
            if slot.as_ref().is_none_or(|v| v.0 != label) {
                // Blend premultiplied glyphs onto transparent black.
                let (bitmap, bits) =
                    unsafe { platform_win::MemoryBitmap::dib32(self.dc, width, height) }?;
                unsafe {
                    std::ptr::write_bytes(bits, 0, (width * height) as usize);
                }
                let text_layer = Text {
                    dc: bitmap.dc(),
                    ..*self
                };
                let local = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                if !text_layer.mask(local, &wide(text), ink, CENTER) {
                    return None;
                }
                *slot = Some((label, bitmap));
            }
            let (_, bitmap) = slot.as_ref()?;
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: 1,
            };
            (unsafe {
                AlphaBlend(
                    self.dc,
                    r.left,
                    r.top,
                    width,
                    height,
                    bitmap.dc(),
                    0,
                    0,
                    width,
                    height,
                    blend,
                )
            } != 0)
                .then_some(())
        });
        if painted.is_none() {
            self.draw(r, &wide(text), ink, CENTER);
        }
    }
}

#[test]
fn static_caption_tiles_match_uncached_text_across_themes_and_languages() {
    let target = super::tests::canvas();
    let dc = target.dc;
    for dpi in [96, 120, 144, 192, 240, 384] {
        let p = |dip| px(dip, dpi);
        let text = Text::new(dc, p(13));
        let width = p(145);
        let height = p(32);
        for label in ["本次不存历史", "Skip history", "本次不存歷史", "复制"] {
            for (ink, bg) in [
                (0x1c2836, 0xffffff),
                (0x1c2836, 0xedece2),
                (0xeaf0ff, 0x373a3c),
                (0xeaf0ff, 0x191d21),
            ] {
                let r = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                let other = RECT {
                    left: width,
                    right: width * 2,
                    ..r
                };
                round(
                    dc,
                    RECT {
                        right: width * 2,
                        ..r
                    },
                    bg,
                    bg,
                    0,
                );
                text.draw(r, &wide(label), ink, CENTER);
                text.caption(Caption::History, other, label, ink);
                // Repeat on a different background and a different origin.
                for y in (0..height).step_by(3) {
                    for x in (0..width).step_by(2) {
                        unsafe {
                            assert_eq!(
                                GetPixel(dc, x, y),
                                GetPixel(dc, x + width, y),
                                "{dpi} {label} {x},{y}"
                            );
                        }
                    }
                }
            }
        }
    }
}

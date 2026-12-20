//! Measure in the same DC and font used to draw each translated paragraph.
//! Native line breaking handles prose. Only oversized tokens need extra breaks.
use super::*;

const WRAP: u32 = DT_LEFT | DT_WORDBREAK;
pub(super) struct Fit {
    font: usize,
    inner: RECT,
    step: i32,
    wrapped: Option<Vec<u16>>,
    extent: (i32, i32),
}

fn break_tokens(dc: HDC, input: &[u16], width: i32, rows: i32) -> Option<Vec<u16>> {
    let mut advance = vec![0i32; input.len()];
    let mut size = SIZE::default();
    if unsafe {
        GetTextExtentExPointW(
            dc,
            input.as_ptr(),
            input.len() as i32,
            i32::MAX,
            null_mut(),
            advance.as_mut_ptr(),
            &mut size,
        )
    } == 0
    {
        return None;
    }
    let mut out = Vec::with_capacity(input.len());
    let (mut start, mut line, mut end) = (0, 1, 0);
    for cluster in String::from_utf16_lossy(input).graphemes(true) {
        let prev = end;
        end += cluster.encode_utf16().count();
        if cluster.contains(['\r', '\n']) {
            line += 1;
            start = advance[end - 1];
        } else if advance[end - 1] - start > width {
            if prev == 0 {
                return None;
            }
            line += 1;
            start = advance[prev - 1];
            if advance[end - 1] - start > width {
                return None;
            }
            out.push(b'\n' as u16);
        }
        if line > rows {
            return None;
        }
        out.extend_from_slice(&input[prev..end]);
    }
    Some(out)
}

impl Fit {
    pub(super) fn measure(
        dc: HDC,
        r: RECT,
        p: &Paragraph,
        fonts: &Fonts,
        sizes: &std::ops::Range<usize>,
    ) -> Option<Self> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 1 || h < fonts.sizes[sizes.end - 1] || p.translated.is_empty() {
            return None;
        }
        let px = if w >= 90 {
            2
        } else if w >= 42 {
            1
        } else {
            0
        };
        for index in sizes.clone() {
            let size = fonts.sizes[index];
            let font = fonts.handles[index];
            if size > h || font.is_null() || unsafe { SelectObject(dc, font) }.is_null() {
                continue;
            }
            let mut m = TEXTMETRICW::default();
            if unsafe { GetTextMetricsW(dc, &mut m) } == 0 || m.tmHeight > h {
                continue;
            }
            let step = m.tmHeight.max(1);
            let mut inner = RECT {
                left: r.left + px,
                right: r.right - px,
                ..r
            };
            if p.vertical {
                let text = String::from_utf16_lossy(&p.translated);
                let count = text.graphemes(true).count();
                if count > ((w - 2 * px) / step * (h / step)) as usize {
                    continue;
                }
                let mut start = 0;
                if text.graphemes(true).any(|cluster| {
                    let end = start + cluster.encode_utf16().count();
                    let mut cell = RECT::default();
                    let height = draw(
                        dc,
                        &mut cell,
                        &p.translated[start..end],
                        DT_SINGLELINE | DT_CALCRECT,
                    );
                    start = end;
                    height <= 0 || height > step || cell.right > step
                }) {
                    continue;
                }
                return Some(Self {
                    font: index,
                    inner,
                    step,
                    wrapped: None,
                    extent: (w, h),
                });
            }
            let mut measured = inner;
            let mut wrapped = None;
            let mut used = draw(dc, &mut measured, &p.translated, WRAP | DT_CALCRECT);
            if used <= 0 || used > h {
                continue;
            }
            if measured.right > inner.right {
                let Some(text) = break_tokens(dc, &p.translated, w - 2 * px, h / step) else {
                    continue;
                };
                measured = inner;
                used = draw(dc, &mut measured, &text, WRAP | DT_CALCRECT);
                wrapped = Some(text);
            }
            if used <= 0
                || used > h
                || measured.right > inner.right
                || measured.bottom > inner.bottom
            {
                continue;
            }
            // Keep labels centered. Anchor a paragraph near its first source
            // line instead of stranding short translations in a tall blank box.
            let extra = (h - used) / 2;
            inner.top += if p.lines.len() > 1 {
                extra.min(step / 4)
            } else {
                extra
            };
            return Some(Self {
                font: index,
                inner,
                step,
                wrapped,
                extent: (measured.right - measured.left + 2 * px, used),
            });
        }
        None
    }

    // A wide available gap need not become a wide solid block. Keep the
    // original baseline and left edge whenever the measured text allows it.
    pub(super) fn compact(&self, original: RECT, available: RECT) -> RECT {
        let (w, h) = self.extent;
        let w = w
            .max(original.right - original.left)
            .min(available.right - available.left);
        let h = h
            .max(original.bottom - original.top)
            .min(available.bottom - available.top);
        let left = original.left.min(available.right - w);
        let top =
            ((original.top + original.bottom - h) / 2).clamp(available.top, available.bottom - h);
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }

    pub(super) fn paint(&self, dc: HDC, body: RECT, p: &Paragraph, fonts: &Fonts) {
        let mut inner = self.inner;
        if unsafe { SelectObject(dc, fonts.handles[self.font]) }.is_null() {
            return;
        }
        if p.vertical {
            vertical(dc, body, inner, self.step, &p.translated);
        } else {
            unsafe {
                FillRect(dc, &body, GetStockObject(DC_BRUSH));
            }
            draw(
                dc,
                &mut inner,
                self.wrapped.as_deref().unwrap_or(&p.translated),
                WRAP,
            );
        }
    }
}

pub(super) fn overlaps(a: RECT, b: RECT) -> bool {
    b.left < b.right
        && b.top < b.bottom
        && a.left < b.right
        && a.right > b.left
        && a.top < b.bottom
        && a.bottom > b.top
}

// Borrow nearby whitespace only when the original box is too small. Keep
// all original lines and already placed translations out of the extension.
pub(super) fn room(screen: Area, r: RECT, index: usize, boxes: &[RECT], dpi: i32) -> RECT {
    if r.left < 0 || r.top < 0 || r.right > screen.w || r.bottom > screen.h {
        return r;
    }
    let dx = (r.right - r.left + pixels(24, dpi)).clamp(pixels(36, dpi), pixels(96, dpi));
    let dy = ((r.bottom - r.top) / 2 + pixels(12, dpi)).clamp(pixels(12, dpi), pixels(36, dpi));
    let mut out = RECT {
        left: (r.left - dx / 2).max(0),
        right: (r.right + dx).min(screen.w),
        ..r
    };
    for (i, &b) in boxes.iter().enumerate() {
        if i == index || !overlaps(out, b) {
            continue;
        }
        if b.right <= r.left {
            out.left = out.left.max(b.right);
        }
        if b.left >= r.right {
            out.right = out.right.min(b.left);
        }
    }
    out.top = (r.top - dy / 2).max(0);
    out.bottom = (r.bottom + dy).min(screen.h);
    for (i, &b) in boxes.iter().enumerate() {
        if i == index || !overlaps(out, b) {
            continue;
        }
        if b.bottom <= r.top {
            out.top = out.top.max(b.bottom);
        }
        if b.top >= r.bottom {
            out.bottom = out.bottom.min(b.top);
        }
    }
    out
}

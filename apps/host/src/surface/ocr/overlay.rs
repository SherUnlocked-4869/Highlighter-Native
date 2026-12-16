//! Fit complete translated paragraphs before covering any original pixels.
//! The source line rectangles are immutable and are also used at pin zoom.
use super::*;
use paragraphs::{Paragraph, Translation};
use unicode_segmentation::UnicodeSegmentation;

const SIZES: [i32; 3] = [15, 14, 13];
struct Fonts([HFONT; 3]);
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.0 {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
    }
}
thread_local! {
    static FONTS:Fonts=Fonts(SIZES.map(|size|unsafe{
        CreateFontW(-size,0,0,0,400,0,0,0,DEFAULT_CHARSET.into(),0,0,
            ANTIALIASED_QUALITY.into(),0,w!("Microsoft YaHei UI"))
    }));
}

fn draw(dc: HDC, rect: &mut RECT, text: &[u16], flags: u32) -> i32 {
    // DrawTextW mutates the buffer only for DT_MODIFYSTRING.
    unsafe {
        DrawTextW(
            dc,
            text.as_ptr().cast_mut(),
            text.len() as i32,
            rect,
            flags | DT_NOPREFIX,
        )
    }
}
fn original(dc: HDC, mut r: RECT, text: &[u16]) {
    if r.bottom - r.top < 8 || r.right <= r.left {
        return;
    }
    unsafe {
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
    }
    draw(
        dc,
        &mut r,
        text,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

fn vertical(dc: HDC, r: RECT, inner: RECT, step: i32, text: &[u16]) -> bool {
    let columns = (inner.right - inner.left) / step;
    let rows = (inner.bottom - inner.top) / step;
    if columns < 1 || rows < 1 {
        return false;
    }
    let value = String::from_utf16_lossy(text);
    if value.graphemes(true).count() > (columns * rows) as usize {
        return false;
    }
    unsafe {
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
    }
    let mut start = 0;
    for (i, part) in value.graphemes(true).enumerate() {
        let right = inner.right - i as i32 / rows * step;
        let top = inner.top + i as i32 % rows * step;
        let mut cell = RECT {
            left: right - step,
            top,
            right,
            bottom: top + step,
        };
        let end = start + part.encode_utf16().count();
        draw(
            dc,
            &mut cell,
            &text[start..end],
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
        start = end;
    }
    true
}

fn translated(dc: HDC, r: RECT, p: &Paragraph, fonts: &Fonts) -> bool {
    if p.translated.is_empty() {
        return false;
    }
    let mut inner = RECT {
        left: r.left + 4,
        top: r.top + 4,
        right: r.right - 4,
        bottom: r.bottom - 4,
    };
    let width = inner.right - inner.left;
    let height = inner.bottom - inner.top;
    if width < 1 || height < 1 {
        return false;
    }
    for (font, size) in fonts.0.into_iter().zip(SIZES) {
        let line_height = (size * 145 + 99) / 100;
        if line_height > (if p.vertical { width } else { height }) || font.is_null() {
            continue;
        }
        if unsafe { SelectObject(dc, font) }.is_null() {
            continue;
        }
        if p.vertical {
            if vertical(dc, r, inner, line_height, &p.translated) {
                return true;
            }
            continue;
        }
        let mut fit = inner;
        let flags = DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL;
        let used = draw(dc, &mut fit, &p.translated, flags | DT_CALCRECT);
        if used <= 0 || used > height || fit.right > inner.right || fit.bottom > inner.bottom {
            continue;
        }
        unsafe {
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
        }
        return draw(dc, &mut inner, &p.translated, flags) != 0;
    }
    false
}

pub(super) fn paint(
    dc: HDC,
    screen: Area,
    source: Area,
    result: &ResultText,
    output: Option<&Translation>,
) {
    let x = |n: i32| (i64::from(n) * i64::from(screen.w) / i64::from(source.w.max(1))) as i32;
    let y = |n: i32| (i64::from(n) * i64::from(screen.h) / i64::from(source.h.max(1))) as i32;
    let bounds = |a: Area| RECT {
        left: x(a.x),
        top: y(a.y),
        right: x(a.x + a.w),
        bottom: y(a.y + a.h),
    };
    if let Some(output) = output {
        // Draw fallback lines last so a neighbouring paragraph's union box
        // can never cover an untranslated original line in another column.
        let mut fallback = Vec::new();
        FONTS.with(|fonts| {
            for p in &output.paragraphs {
                if !translated(dc, bounds(p.bounds), p, fonts) {
                    fallback.extend_from_slice(&p.lines);
                }
            }
        });
        dib::select_caption_font(dc);
        for i in fallback {
            let (area, text) = &result.lines[i];
            original(dc, bounds(*area), text);
        }
    } else {
        for (area, text) in &result.lines {
            original(dc, bounds(*area), text);
        }
    }
}

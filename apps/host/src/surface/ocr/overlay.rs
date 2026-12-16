//! Fit complete translated paragraphs before covering any original pixels.
//! The source line rectangles are immutable and are also used at pin zoom.
use super::*;
use paragraphs::Paragraph;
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

fn bounds(image: Area, source: Area, a: Area) -> RECT {
    let x =
        |n: i32| image.x + (i64::from(n) * i64::from(image.w) / i64::from(source.w.max(1))) as i32;
    let y =
        |n: i32| image.y + (i64::from(n) * i64::from(image.h) / i64::from(source.h.max(1))) as i32;
    RECT {
        left: x(a.x),
        top: y(a.y),
        right: x(a.x + a.w),
        bottom: y(a.y + a.h),
    }
}

fn visible(screen: Area, r: RECT) -> bool {
    r.right > 0
        && r.bottom > 0
        && r.left < screen.w
        && r.top < screen.h
        && r.right > r.left
        && r.bottom > r.top
}

fn marker(screen: Area, r: RECT, index: usize, top_limit: i32) -> Option<RECT> {
    let width = if index >= 999 {
        38
    } else if index >= 99 {
        30
    } else {
        24
    };
    if !visible(screen, r) || screen.h < top_limit + 24 || screen.w < width {
        return None;
    }
    let left = (r.left - width - 2).clamp(0, screen.w - width);
    let top = r.top.clamp(top_limit, screen.h - 24);
    Some(RECT {
        left,
        top,
        right: left + width,
        bottom: top + 24,
    })
}

pub(super) fn hit(
    screen: Area,
    image: Area,
    source: Area,
    view: &View,
    (x, y): Pt,
    double: bool,
) -> Option<usize> {
    let top_limit = view
        .controls(screen)
        .map(|(_, _, r)| r.bottom + 2)
        .max()
        .unwrap_or(32);
    let result = view.result.as_ref()?;
    let translation = view.translated.as_ref()?;
    let contains = |r: RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
    for (i, p) in translation.paragraphs.iter().enumerate().rev() {
        let r = bounds(image, source, p.bounds);
        if marker(screen, r, i, top_limit).is_some_and(contains) {
            return Some(i);
        }
    }
    if double {
        for (i, p) in translation.paragraphs.iter().enumerate().rev() {
            if view.show_translation
                && !p.translated.is_empty()
                && contains(bounds(image, source, p.bounds))
                || p.lines
                    .iter()
                    .any(|&n| contains(bounds(image, source, result.lines[n].0)))
            {
                return Some(i);
            }
        }
    }
    None
}

fn decorate(dc: HDC, screen: Area, r: RECT, i: usize, active: bool, top_limit: i32) {
    let Some(mut tag) = marker(screen, r, i, top_limit) else {
        return;
    };
    unsafe {
        if active {
            SetDCBrushColor(dc, 0xe58616);
            let brush = GetStockObject(DC_BRUSH);
            FrameRect(dc, &r, brush);
            let inner = RECT {
                left: r.left + 1,
                top: r.top + 1,
                right: r.right - 1,
                bottom: r.bottom - 1,
            };
            FrameRect(dc, &inner, brush);
        }
        SetDCPenColor(dc, 0x9e5d14);
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, if active { 0xa95a14 } else { 0xfff3e9 });
        SelectObject(dc, GetStockObject(DC_BRUSH));
        RoundRect(dc, tag.left, tag.top, tag.right, tag.bottom, 10, 10);
        SetTextColor(dc, if active { 0xffffff } else { 0x583614 });
        DrawTextW(
            dc,
            wide(&(i + 1).to_string()).as_mut_ptr(),
            -1,
            &mut tag,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

pub(super) fn paint(
    dc: HDC,
    screen: Area,
    image: Area,
    source: Area,
    result: &ResultText,
    view: &View,
) {
    let rect = |a| bounds(image, source, a);
    let line = |i: usize| {
        let (area, text) = &result.lines[i];
        let r = rect(*area);
        if visible(screen, r) {
            original(dc, r, text);
        }
    };
    if let Some(output) = view.translated.as_ref().filter(|_| view.show_translation) {
        // Fallback lines are last: a neighbouring paragraph's union box
        // must never cover an untranslated line in another column.
        let mut fallback = Vec::new();
        FONTS.with(|fonts| {
            for p in &output.paragraphs {
                let r = rect(p.bounds);
                if visible(screen, r) && !translated(dc, r, p, fonts) {
                    fallback.extend_from_slice(&p.lines);
                }
            }
        });
        // Locally rescanned lines are not sent to the provider merely
        // because a translation was already open.
        let covered = output
            .paragraphs
            .iter()
            .map(|p| p.lines.len())
            .sum::<usize>();
        fallback.extend(covered..result.lines.len());
        dib::select_caption_font(dc);
        for i in fallback {
            line(i);
        }
    } else {
        for i in 0..result.lines.len() {
            line(i);
        }
    }
    if let Some(t) = view.translated.as_ref().filter(|_| !view.translating) {
        let top_limit = view
            .controls(screen)
            .map(|(_, _, r)| r.bottom + 2)
            .max()
            .unwrap_or(32);
        for (i, p) in t.paragraphs.iter().enumerate() {
            decorate(
                dc,
                screen,
                rect(p.bounds),
                i,
                t.active == Some(i),
                top_limit,
            );
        }
    }
}

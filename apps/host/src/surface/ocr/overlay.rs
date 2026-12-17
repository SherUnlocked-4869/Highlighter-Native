//! Fit complete translated paragraphs before covering any original pixels.
//! The source line rectangles are immutable and are also used at pin zoom.
use super::*;
use paragraphs::Paragraph;
use unicode_segmentation::UnicodeSegmentation;

mod flow;
const SIZES: [i32; 10] = [26, 22, 19, 17, 15, 14, 13, 12, 11, 10];
struct Fonts([HFONT; SIZES.len()]);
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
// Trailing whitespace never draws, but DT_CALCRECT still adds its advance to
// the measured width. Trim it only for this overlay pass so the visible line
// can use the largest font that fits; the OCR result text itself is untouched.
fn display(text: &[u16]) -> &[u16] {
    let (mut end, mut keep) = (0, 0);
    for ch in char::decode_utf16(text.iter().copied()) {
        match ch {
            Ok(ch) => {
                end += ch.len_utf16();
                if !ch.is_whitespace() {
                    keep = end;
                }
            }
            Err(_) => {
                end += 1;
                keep = end;
            }
        }
    }
    &text[..keep]
}

fn original(dc: HDC, mut r: RECT, text: &[u16]) {
    if r.bottom - r.top < 8 || r.right <= r.left {
        return;
    }
    let text = display(text);
    if text.is_empty() {
        return;
    }
    // Never replace a small but complete source line with clipped OCR. Try
    // the caller's 18px caption font first, then shrink through the shared
    // sizes until the whole line is measured inside its immutable rectangle.
    let flags = DT_LEFT | DT_SINGLELINE;
    let mut needed = r;
    if draw(dc, &mut needed, text, flags | DT_CALCRECT) > 0
        && needed.right <= r.right
        && needed.bottom <= r.bottom
    {
        unsafe {
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
        }
        draw(dc, &mut r, text, flags | DT_VCENTER);
        return;
    }
    FONTS.with(|fonts| {
        for (index, size) in SIZES.into_iter().enumerate() {
            if size >= 18 {
                continue;
            }
            let font = fonts.0[index];
            if font.is_null() {
                continue;
            }
            let previous = unsafe { SelectObject(dc, font) };
            if previous.is_null() {
                continue;
            }
            let mut needed = r;
            let fits = draw(dc, &mut needed, text, flags | DT_CALCRECT) > 0
                && needed.right <= r.right
                && needed.bottom <= r.bottom;
            if fits {
                unsafe {
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                }
                let mut body = r;
                draw(dc, &mut body, text, flags | DT_VCENTER);
            }
            // Always restore so the next line again starts from the caller's
            // caption font instead of this candidate's size.
            unsafe {
                SelectObject(dc, previous);
            }
            if fits {
                return;
            }
        }
    });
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

#[derive(Default)]
pub(super) struct Layout {
    key: Option<(Area, Area, Area, u64, usize, bool)>,
    slots: Vec<Slot>,
    pub(super) overflow: Option<usize>,
}
struct Slot {
    body: RECT,
    tag: Option<RECT>,
    fit: Option<flow::Fit>,
    overflow: bool,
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

fn marker(
    screen: Area,
    r: RECT,
    index: usize,
    top_limit: i32,
    overflow: bool,
    occupied: &[RECT],
) -> Option<RECT> {
    let width = if overflow {
        40
    } else if index >= 999 {
        38
    } else if index >= 99 {
        30
    } else {
        24
    };
    if !visible(screen, r) || screen.h < top_limit + 24 || screen.w < width {
        return None;
    }
    let y = r.top.clamp(top_limit, screen.h - 24);
    let x = r.left.clamp(0, screen.w - width);
    [
        (r.left - width - 2, y),
        (r.right + 2, y),
        (x, r.bottom + 1),
        (x, r.top - 25),
    ]
    .into_iter()
    .filter(|&(left, top)| {
        left >= 0 && top >= top_limit && left + width <= screen.w && top + 24 <= screen.h
    })
    .map(|(left, top)| RECT {
        left,
        top,
        right: left + width,
        bottom: top + 24,
    })
    .find(|&tag| !occupied.iter().any(|&other| flow::overlaps(tag, other)))
}

impl Layout {
    fn prepare(
        &mut self,
        dc: HDC,
        screen: Area,
        image: Area,
        source: Area,
        view: &View,
        result: &ResultText,
        fonts: &Fonts,
    ) {
        let Some(t) = view.translated.as_ref() else {
            return;
        };
        let key = (
            Area {
                x: 0,
                y: 0,
                ..screen
            },
            image,
            source,
            t.revision,
            result.lines.len(),
            view.show_translation,
        );
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.overflow = None;
        self.slots.clear();
        let mut boxes = t
            .paragraphs
            .iter()
            .map(|p| bounds(image, source, p.bounds))
            .collect::<Vec<_>>();
        let covered = t.paragraphs.iter().map(|p| p.lines.len()).sum::<usize>();
        boxes.extend(
            result
                .lines
                .iter()
                .skip(covered)
                .map(|(a, _)| bounds(image, source, *a)),
        );
        for (i, p) in t.paragraphs.iter().enumerate() {
            let r = boxes[i];
            let mut body = r;
            let mut fit = None;
            let translating =
                view.show_translation && !p.translated.is_empty() && visible(screen, r);
            // Do not paint through a neighbouring source when two OCR
            // unions overlap. Both paragraphs remain accessible in review.
            if translating
                && !boxes
                    .iter()
                    .enumerate()
                    .any(|(j, &b)| i != j && flow::overlaps(r, b))
            {
                let pitch = if p.vertical {
                    r.right - r.left
                } else {
                    (r.bottom - r.top) / p.lines.len().max(1) as i32
                };
                let preferred = (pitch * 4 / 5).clamp(14, 26);
                fit = flow::Fit::measure(dc, r, p, fonts, preferred);
                if fit.is_none() {
                    let room = flow::room(screen, r, i, &boxes);
                    let tight = RECT {
                        top: room.top.max(r.top - 3),
                        bottom: room.bottom.min(r.bottom + 3),
                        ..r
                    };
                    for area in [tight, room] {
                        if let Some(measured) = flow::Fit::measure(dc, area, p, fonts, preferred) {
                            let compact = measured.compact(r, area);
                            if let Some(smaller) =
                                flow::Fit::measure(dc, compact, p, fonts, preferred)
                            {
                                body = compact;
                                fit = Some(smaller);
                            } else {
                                body = area;
                                fit = Some(measured);
                            }
                            boxes[i] = body;
                            break;
                        }
                    }
                }
            }
            let overflow = translating && fit.is_none();
            if overflow {
                self.overflow.get_or_insert(i);
            }
            self.slots.push(Slot {
                body,
                tag: None,
                fit,
                overflow,
            });
        }
        let top = view
            .controls(screen)
            .map(|(_, _, r)| r.bottom + 2)
            .max()
            .unwrap_or(32);
        for (i, slot) in self.slots.iter_mut().enumerate() {
            slot.tag = marker(screen, slot.body, i, top, slot.overflow, &boxes);
            if let Some(tag) = slot.tag {
                boxes.push(tag);
            }
        }
    }
}

pub(super) fn hit(
    screen: Area,
    image: Area,
    source: Area,
    view: &View,
    (x, y): Pt,
    double: bool,
) -> Option<usize> {
    let result = view.result.as_ref()?;
    let translation = view.translated.as_ref()?;
    let layout = view.layout.borrow();
    let current = layout.key
        == Some((
            Area {
                x: 0,
                y: 0,
                ..screen
            },
            image,
            source,
            translation.revision,
            result.lines.len(),
            view.show_translation,
        ));
    let contains = |r: RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
    if current
        && let Some(index) = layout
            .slots
            .iter()
            .rposition(|slot| slot.tag.is_some_and(contains))
    {
        return Some(index);
    }
    if double {
        for (i, p) in translation.paragraphs.iter().enumerate().rev() {
            if view.show_translation
                && !p.translated.is_empty()
                && contains(if current {
                    layout.slots[i].body
                } else {
                    bounds(image, source, p.bounds)
                })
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

fn decorate(dc: HDC, slot: &Slot, i: usize, active: bool) {
    let r = slot.body;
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
        let Some(mut tag) = slot.tag else {
            return;
        };
        SetDCPenColor(dc, 0x9e5d14);
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, if active { 0xa95a14 } else { 0xfff3e9 });
        SelectObject(dc, GetStockObject(DC_BRUSH));
        RoundRect(dc, tag.left, tag.top, tag.right, tag.bottom, 10, 10);
        SetTextColor(dc, if active { 0xffffff } else { 0x583614 });
        let label = if slot.overflow {
            tr("全文").to_owned()
        } else {
            (i + 1).to_string()
        };
        DrawTextW(
            dc,
            wide(&label).as_mut_ptr(),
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
    if !view.show_translation || view.translated.is_none() {
        for i in 0..result.lines.len() {
            line(i);
        }
    }
    let Some(t) = &view.translated else {
        return;
    };
    let mut layout = view.layout.borrow_mut();
    FONTS.with(|fonts| {
        layout.prepare(dc, screen, image, source, view, result, fonts);
        if view.show_translation {
            // The immutable pin has already been painted. Leave its original
            // pixels intact for missing, pending and over-budget translations.
            for (p, slot) in t.paragraphs.iter().zip(layout.slots.iter()) {
                if let Some(fit) = &slot.fit {
                    fit.paint(dc, slot.body, p, fonts);
                }
            }
        }
    });
    dib::select_caption_font(dc);
    if !view.translating {
        for (i, slot) in layout.slots.iter().enumerate() {
            decorate(dc, slot, i, t.active == Some(i));
        }
    }
}

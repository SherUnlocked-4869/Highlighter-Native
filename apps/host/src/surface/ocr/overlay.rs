//! Fit complete translated paragraphs before covering any original pixels.
//! The source line rectangles are immutable and are also used at pin zoom.
use super::*;
use paragraphs::Paragraph;
use unicode_segmentation::UnicodeSegmentation;

mod flow;
mod ink;
#[cfg(test)]
mod tests;

// The OCR inspection view still fits individual source lines. Translations
// use a separate scale so a narrow box never quietly drops below 14 DIP.
const SIZES: [i32; 10] = [26, 22, 19, 17, 15, 14, 13, 12, 11, 10];
const TRANSLATION: [i32; 10] = [32, 28, 25, 22, 20, 18, 17, 16, 15, 14];
fn pixels(dip: i32, dpi: i32) -> i32 {
    (dip * dpi.clamp(96, 480) + 95) / 96
}
struct Fonts {
    sizes: [i32; SIZES.len()],
    handles: [HFONT; SIZES.len()],
}
impl Fonts {
    fn new(sizes: [i32; SIZES.len()]) -> Self {
        let handles = sizes.map(|size| unsafe {
            CreateFontW(
                -size,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                0,
                w!("Microsoft YaHei UI"),
            )
        });
        Self { sizes, handles }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.handles {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
    }
}
thread_local! {
    static FONTS: Fonts = Fonts::new(SIZES);
    static SCALED: RefCell<Option<Fonts>> = const { RefCell::new(None) };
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
            let font = fonts.handles[index];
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

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    viewport: (i32, i32),
    image: Area,
    source: Area,
    revision: u64,
    lines: usize,
    dpi: i32,
    translating: bool,
}

impl LayoutKey {
    fn new(
        screen: Area,
        image: Area,
        source: Area,
        view: &View,
        revision: u64,
        lines: usize,
    ) -> Self {
        Self {
            viewport: (screen.w, screen.h),
            image,
            source,
            revision,
            lines,
            dpi: view.dpi,
            translating: view.translating,
        }
    }
}

#[derive(Default)]
pub(super) struct Layout {
    key: Option<LayoutKey>,
    slots: Vec<Slot>,
    colors: Vec<Option<ink::Ink>>,
    pub(super) overflow: Option<usize>,
    pub(super) overflow_count: usize,
    pub(super) visible_count: usize,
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

fn is_prose(p: &Paragraph) -> bool {
    !p.vertical && matches!(p.role(), "body" | "list")
}

// Use the whole page, including pending and offscreen lines. Neither a late
// translation nor scrolling the viewport should change adjacent body sizes.
fn body_pitch(
    paragraphs: &[Paragraph],
    result: &ResultText,
    image: Area,
    source: Area,
) -> Option<i32> {
    let mut heights = paragraphs
        .iter()
        .filter(|p| is_prose(p))
        .flat_map(|p| &p.lines)
        .map(|&i| result.lines[i].0.h)
        .filter(|&h| h > 0)
        .collect::<Vec<_>>();
    if heights.len() < 3 {
        return None;
    }
    let middle = heights.len() / 2;
    let median = *heights.select_nth_unstable(middle).1;
    Some((i64::from(median) * i64::from(image.h) / i64::from(source.h.max(1))) as i32)
}

fn font_range(fonts: &Fonts, p: &Paragraph, r: RECT, body: Option<i32>) -> std::ops::Range<usize> {
    let common = body.filter(|_| is_prose(p));
    let pitch = common.unwrap_or_else(|| {
        if p.vertical {
            r.right - r.left
        } else {
            (r.bottom - r.top) / p.lines.len().max(1) as i32
        }
    });
    let n = fonts.sizes.len();
    let start = fonts
        .sizes
        .iter()
        .position(|&size| size <= pitch * 4 / 5)
        .unwrap_or(n - 1);
    // Allow at most two smaller steps in running prose. If that still fails,
    // leave the source intact and offer the full translation in the reader.
    start..if common.is_some() {
        (start + 3).min(n)
    } else {
        n
    }
}

fn marker(screen: Area, r: RECT, top_limit: i32, dpi: i32, occupied: &[RECT]) -> Option<RECT> {
    let width = pixels(46, dpi);
    let height = pixels(24, dpi);
    let gap = pixels(3, dpi);
    if !visible(screen, r) || screen.h < top_limit + height || screen.w < width {
        return None;
    }
    let y = r.top.clamp(top_limit, screen.h - height);
    let x = r.left.clamp(0, screen.w - width);
    [
        (r.left - width - gap, y),
        (r.right + gap, y),
        (x, r.bottom + gap),
        (x, r.top - height - gap),
    ]
    .into_iter()
    .filter(|&(left, top)| {
        left >= 0 && top >= top_limit && left + width <= screen.w && top + height <= screen.h
    })
    .map(|(left, top)| RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
    .find(|&tag| !occupied.iter().any(|&other| flow::overlaps(tag, other)))
}

impl Layout {
    pub(super) fn is_link(&mut self, source_dc: HDC, p: &Paragraph) -> bool {
        let id = p.lines[0];
        if id >= self.colors.len() {
            self.colors.resize(id + 1, None);
        }
        self.colors[id]
            .get_or_insert_with(|| ink::Ink::sample(source_dc, p.bounds))
            .link
    }

    fn clear(&mut self) {
        self.key = None;
        self.overflow = None;
        self.overflow_count = 0;
        self.visible_count = 0;
        self.slots.clear();
    }

    fn prepare(
        &mut self,
        dc: HDC,
        screen: Area,
        image: Area,
        source: Area,
        view: &View,
        fonts: &Fonts,
    ) {
        let (Some(t), Some(result)) = (view.translated.as_ref(), view.result.as_ref()) else {
            return;
        };
        let key = LayoutKey::new(screen, image, source, view, t.revision, result.lines.len());
        if self.key == Some(key) {
            return;
        }
        self.clear();
        self.key = Some(key);
        // Local rescans can insert paragraphs anywhere in reading order. The
        // first immutable OCR line ID, unlike the paragraph index, stays put.
        self.colors.resize(result.lines.len(), None);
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
        let common = body_pitch(&t.paragraphs, result, image, source);
        for (i, p) in t.paragraphs.iter().enumerate() {
            let r = boxes[i];
            let mut body = r;
            let mut fit = None;
            // Skipped boxes still protect the original pixels from neighbouring
            // text expansion and overflow tags, even with a cached translation.
            let translating = !p.skipped && !p.translated.is_empty() && visible(screen, r);
            if translating {
                self.visible_count += 1;
            }
            // Do not paint through a neighbouring source when two OCR
            // unions overlap. Both paragraphs remain accessible in review.
            if translating
                && !boxes
                    .iter()
                    .enumerate()
                    .any(|(j, &b)| i != j && flow::overlaps(r, b))
            {
                let sizes = font_range(fonts, p, r, common);
                fit = flow::Fit::measure(dc, r, p, fonts, &sizes);
                if fit.is_none() {
                    let room = flow::room(screen, r, i, &boxes, view.dpi);
                    let extra = pixels(3, view.dpi);
                    let tight = RECT {
                        top: room.top.max(r.top - extra),
                        bottom: room.bottom.min(r.bottom + extra),
                        ..r
                    };
                    for area in [tight, room] {
                        if let Some(measured) = flow::Fit::measure(dc, area, p, fonts, &sizes) {
                            let compact = measured.compact(r, area);
                            if let Some(smaller) = flow::Fit::measure(dc, compact, p, fonts, &sizes)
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
                self.overflow_count += 1;
            }
            self.slots.push(Slot {
                body,
                tag: None,
                fit,
                overflow,
            });
        }
        if self.overflow.is_none() || view.translating {
            return;
        }
        let top = view
            .controls(screen)
            .map(|(_, _, r)| r.bottom + 2)
            .max()
            .unwrap_or(32);
        for slot in self.slots.iter_mut().filter(|s| s.overflow) {
            slot.tag = marker(screen, slot.body, top, view.dpi, &boxes);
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
    if matches!(view.mode, DisplayMode::Image) {
        return None;
    }
    let result = view.result.as_ref()?;
    let translation = view.translated.as_ref()?;
    let layout = view.layout.borrow();
    let current = view.mode == DisplayMode::Overlay
        && view.show_translation
        && layout.key
            == Some(LayoutKey::new(
                screen,
                image,
                source,
                view,
                translation.revision,
                result.lines.len(),
            ));
    let contains = |r: RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
    if current
        && let Some(i) = layout
            .slots
            .iter()
            .position(|slot| slot.tag.is_some_and(contains))
    {
        return Some(i);
    }
    // A tag may have no free space. Its paragraph is always clickable. Where
    // two paragraph unions overlap, prefer an actual source line to whitespace.
    let selectable = |i: usize| {
        double || matches!(view.mode, DisplayMode::Compare) || (current && layout.slots[i].overflow)
    };
    let mut fallback = None;
    for (i, p) in translation.paragraphs.iter().enumerate() {
        if !selectable(i) {
            continue;
        }
        let body = if current {
            layout.slots[i].body
        } else {
            bounds(image, source, p.bounds)
        };
        if !contains(body) {
            continue;
        }
        if p.lines
            .iter()
            .any(|&n| contains(bounds(image, source, result.lines[n].0)))
        {
            return Some(i);
        }
        fallback.get_or_insert(i);
    }
    fallback
}

fn outline(dc: HDC, body: RECT, dpi: i32) {
    // Place the frame outside the text, especially for tightly cropped glyphs.
    unsafe {
        SetDCBrushColor(dc, 0xe58616);
        let brush = GetStockObject(DC_BRUSH);
        for n in 1..=pixels(2, dpi) {
            let edge = RECT {
                left: body.left - n,
                right: body.right + n,
                top: body.top - n,
                bottom: body.bottom + n,
            };
            FrameRect(dc, &edge, brush);
        }
    }
}

fn badge(dc: HDC, mut tag: RECT, view: &View) {
    unsafe {
        let action = view.theme.button(true, false, false, false, false);
        crate::chrome::round(
            dc,
            tag,
            colorref(action.fill),
            colorref(action.edge),
            pixels((view.theme.button_radius * 2).min(10), view.dpi),
        );
        SetTextColor(dc, colorref(action.ink));
        DrawTextW(
            dc,
            wide(tr("全文")).as_mut_ptr(),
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
    source_dc: HDC,
) {
    let mut layout = view.layout.borrow_mut();
    let overlay = matches!(view.mode, DisplayMode::Overlay);
    let Some(t) = view
        .translated
        .as_ref()
        .filter(|_| overlay && view.show_translation)
    else {
        layout.clear();
        if overlay && !view.show_translation {
            for (area, text) in &result.lines {
                let r = bounds(image, source, *area);
                if visible(screen, r) {
                    original(dc, r, text);
                }
            }
        }
        if !matches!(view.mode, DisplayMode::Image)
            && let Some(t) = &view.translated
            && let Some(p) = t.active.and_then(|i| t.paragraphs.get(i))
        {
            let r = bounds(image, source, p.bounds);
            if visible(screen, r) {
                outline(dc, r, view.dpi);
            }
        }
        return;
    };
    SCALED.with_borrow_mut(|cache| {
        let sizes = TRANSLATION.map(|size| pixels(size, view.dpi));
        if cache.as_ref().is_none_or(|fonts| fonts.sizes != sizes) {
            *cache = Some(Fonts::new(sizes));
        }
        let fonts = cache.as_ref().unwrap();
        layout.prepare(dc, screen, image, source, view, fonts);
        let Layout { slots, colors, .. } = &mut *layout;
        // Missing, pending and overflowing translations retain the source pixels.
        for (p, slot) in t.paragraphs.iter().zip(slots.iter()) {
            if let Some(fit) = &slot.fit {
                let ink =
                    colors[p.lines[0]].get_or_insert_with(|| ink::Ink::sample(source_dc, p.bounds));
                unsafe {
                    SetDCBrushColor(dc, ink.background);
                    SetTextColor(dc, ink.foreground);
                }
                fit.paint(dc, slot.body, p, fonts);
            }
        }
        if !view.translating {
            unsafe {
                SelectObject(dc, fonts.handles[TRANSLATION.len() - 1]);
            }
            for tag in slots.iter().filter_map(|s| s.tag) {
                badge(dc, tag, view);
            }
        }
        if let Some(slot) = t.active.and_then(|i| slots.get(i))
            && visible(screen, slot.body)
        {
            outline(dc, slot.body, view.dpi);
        }
        dib::select_caption_font(dc);
    });
}

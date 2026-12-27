//! The pin and comparison window are alternative presentations of the same
//! source. Only transfer geometry when switching between them.
use super::*;
use crate::comparison::ReadingPosition;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scale {
    Width,
    Whole,
    Percent(i32),
}

#[derive(Clone, Copy)]
pub(super) struct Reader {
    prior: (Area, Option<long_view::View>),
    scale: Scale,
    changing: bool,
}

fn prefer_comparison(t: &paragraphs::Translation, layout: &overlay::Layout, long: bool) -> bool {
    let prose = t
        .paragraphs
        .iter()
        .filter(|p| p.role() == "body" && p.lines.len() >= 2)
        .map(|p| p.lines.len())
        .sum::<usize>();
    let dense = layout.overflow_count > 0
        && (layout.overflow_count == layout.visible_count
            || (layout.overflow_count >= 2 && layout.overflow_count * 4 >= layout.visible_count));
    long || dense
        || prose >= 5
        || t.paragraphs
            .iter()
            .any(|p| p.source.chars().take(180).count() == 180)
        || t.paragraphs
            .iter()
            .any(|p| p.bounds.w <= 0 || p.bounds.h <= 0)
        || t.failed > 0
}

pub(super) fn translation_ready(hwnd: HWND) {
    // Evaluate after a complete layout, never from inside WM_PAINT or a map borrow.
    if pin::interactive_id(hwnd).is_none() || unsafe { IsWindowVisible(hwnd) } == 0 {
        return;
    }
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
        UpdateWindow(hwnd);
    }
    let show = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        let t = v.translated.as_ref()?;
        Some(
            !v.manual_mode
                && v.visible
                && v.show_translation
                && v.plain.is_null()
                && !v.marks.active()
                && !c.editor.busy()
                && !v.loading
                && !t.paragraphs.is_empty()
                && prefer_comparison(t, &v.layout.borrow(), c.editor.pin.long.is_some()),
        )
    });
    if show == Some(true) {
        review::automatic(hwnd);
    }
}

pub(super) fn switch(hwnd: HWND, action: Action) {
    let allowed = CANVASES.with_borrow(|all| {
        all.get(&hwnd).is_some_and(|c| {
            let v = &c.editor.recognition;
            v.translated.is_some() && !v.translating && v.plain.is_null()
        })
    });
    if !allowed {
        return;
    }
    review::hide(hwnd);
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        v.visible = true;
        v.manual_mode = true;
        v.show_translation = true;
        v.marks.disable();
        v.scan = None;
        v.mode = if action == Action::OriginalImage {
            DisplayMode::Image
        } else {
            DisplayMode::Overlay
        };
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn scaled(value: i32, numerator: i32, denominator: i32) -> i32 {
    ((i64::from(value) * i64::from(numerator) + i64::from(denominator / 2))
        / i64::from(denominator.max(1)))
    .clamp(0, i64::from(i32::MAX)) as i32
}

struct Viewport {
    pin: Area,
    image: Area,
}

fn window_bounds(work: RECT, dpi: i32, anchor: Area, size: Option<[i32; 2]>) -> [i32; 4] {
    let [width, height] = size.unwrap_or([1080, 790]);
    let w = scaled(width.max(350), dpi, 96).min((work.right - work.left).max(1));
    let h = scaled(height.max(500), dpi, 96).min((work.bottom - work.top).max(1));
    let x = anchor.x.clamp(work.left, (work.right - w).max(work.left));
    let y = anchor.y.clamp(work.top, (work.bottom - h).max(work.top));
    [x, y, x + w, y + h]
}

/// Opening a comparison must not resize the pin or move it to make room
/// for a second top-level window. It stays usable until the first frame.
pub(super) fn window(hwnd: HWND) -> Option<[i32; 4]> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let dpi = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        GetDpiForWindow(hwnd).max(96) as i32
    };
    CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        Some(window_bounds(
            info.rcWork,
            dpi,
            c.screen,
            c.editor.recognition.review_size,
        ))
    })
}

fn layout(work: RECT, dpi: i32, anchor: Area, src: Area, prev: Area, scale: Scale) -> Viewport {
    let px = |v| scaled(v, dpi, 96);
    let width = (work.right - work.left).max(1);
    let height = (work.bottom - work.top).max(1);
    let room_w = width.min(px(620));
    let room_h = height.min(px(860));
    let (num, den) = match scale {
        Scale::Percent(n) => (n, 100),
        Scale::Whole
            if i64::from(src.h) * i64::from(room_w) > i64::from(room_h) * i64::from(src.w) =>
        {
            (room_h.min(src.h), src.h)
        }
        _ => (room_w.min(src.w), src.w),
    };
    let w = scaled(src.w, num, den).max(1);
    let h = scaled(src.h, num, den).max(1);
    let pw = w.min(room_w);
    let ph = h.min(room_h);
    let x = anchor.x.clamp(work.left, (work.right - pw).max(work.left));
    let y = anchor.y.clamp(work.top, (work.bottom - ph).max(work.top));
    let image = Area {
        x: -scaled(-prev.x, w, prev.w).min(w - pw),
        y: -scaled(-prev.y, h, prev.h).min(h - ph),
        w,
        h,
    };
    Viewport {
        pin: Area { x, y, w: pw, h: ph },
        image,
    }
}

fn place(hwnd: HWND, a: Area) -> bool {
    unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            a.x,
            a.y,
            a.w,
            a.h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
        ) != 0
    }
}

fn arrange(
    hwnd: HWND,
    suggested: Option<RECT>,
    scale: Option<i32>,
    returning: Option<(ReadingPosition, i32)>,
) -> Option<()> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let dpi = unsafe {
        let monitor = suggested.map_or_else(
            || MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            |r| MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST),
        );
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        returning.map_or_else(|| GetDpiForWindow(hwnd).max(96) as i32, |(_, dpi)| dpi)
    };
    let (id, old, pair) = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        if !c.pinned || !c.pass.interactive() || c.selection.w <= 0 || c.selection.h <= 0 {
            return None;
        }
        let old = (
            c.screen,
            c.editor.pin.long.as_deref().copied(),
            c.editor.recognition.reader.as_deref().copied(),
        );
        if old.1.is_none() {
            // An ordinary pin acquires scroll chrome only on entering reading mode.
            c.editor.toolbar_theme = platform_win::appearance::ToolbarTheme::load();
        }
        let prev = returning.map_or_else(
            || c.pin_view(),
            |(position, _)| source_origin(c.selection, position.origin),
        );
        let v = &mut c.editor.recognition;
        let reader = v.reader.get_or_insert_with(|| {
            Box::new(Reader {
                prior: (old.0, old.1),
                scale: if old.1.is_none() && old.0.w != c.selection.w {
                    Scale::Percent(scaled(100, old.0.w, c.selection.w).clamp(1, 400))
                } else {
                    Scale::Width
                },
                changing: false,
            })
        });
        if reader.changing {
            return None;
        }
        reader.changing = true;
        if let Some(value) = scale {
            reader.scale = match value {
                -1 => Scale::Whole,
                0 => Scale::Width,
                x => Scale::Percent(x.clamp(1, 400)),
            };
        }
        let anchor = suggested.map_or(c.screen, |r| Area {
            x: r.left,
            y: r.top,
            ..c.screen
        });
        let viewport = layout(info.rcWork, dpi, anchor, c.selection, prev, reader.scale);
        c.screen = viewport.pin;
        let mut view = long_view::View::reader(viewport.image, viewport.pin, old.1.as_ref(), dpi);
        // A tall or wide source may fit the maximized reader but extend
        // outside the smaller pin. Keep the selected passage reachable.
        if returning.is_some()
            && let Some(t) = v.translated.as_ref()
            && let Some(p) = t.active.and_then(|i| t.paragraphs.get(i))
            && outside(&viewport, c.selection, p.bounds)
        {
            view.reveal(viewport.pin, c.selection, p.bounds);
        }
        c.editor.pin.long = Some(Box::new(view));
        Some((c.editor.pin.id, old, viewport))
    })?;
    let placed = pair.pin == old.0 || place(hwnd, pair.pin);
    update(hwnd, |c| {
        if c.editor.pin.id != id {
            return;
        }
        if !placed {
            c.screen = old.0;
            c.editor.pin.long = old.1.map(Box::new);
            c.editor.recognition.reader = old.2.map(Box::new);
        } else if let Some(reader) = &mut c.editor.recognition.reader {
            reader.changing = false;
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
    (placed && pin::interactive_id(hwnd) == Some(id)).then_some(())
}

fn outside(viewport: &Viewport, src: Area, rect: Area) -> bool {
    if rect.w <= 0 || rect.h <= 0 {
        return false;
    }
    let image = viewport.image;
    let left = scaled(rect.x, image.w, src.w) + image.x;
    let top = scaled(rect.y, image.h, src.h) + image.y;
    left >= viewport.pin.w
        || top >= viewport.pin.h
        || left + scaled(rect.w, image.w, src.w) <= 0
        || top + scaled(rect.h, image.h, src.h) <= 0
}

fn source_origin(source: Area, origin: [f32; 2]) -> Area {
    Area {
        x: -(origin[0].round() as i32).clamp(0, source.w),
        y: -(origin[1].round() as i32).clamp(0, source.h),
        ..source
    }
}

pub(super) fn resume_position(c: &Canvas, key: usize, explicit: bool) -> Option<ReadingPosition> {
    let v = &c.editor.recognition;
    let mut pos = v.position?;
    // A click on an overflow paragraph is an explicit jump, not a request
    // to restore the previously scrolled paragraph with the same id.
    if explicit || pos.active != key {
        // Force a fresh reveal in both panes without discarding text size,
        // panel split or zoom. OCR line IDs are strictly below 2048.
        pos.first = usize::MAX;
    }
    Some(pos)
}

fn remember_viewport(c: &mut Canvas) {
    let image = c.pin_view();
    let v = &mut c.editor.recognition;
    let (Some(reader), Some(position)) = (&v.reader, &mut v.position) else {
        return;
    };
    position.zoom = match reader.scale {
        Scale::Width => 0,
        Scale::Whole => -1,
        Scale::Percent(z) => z,
    };
    position.origin = [
        scaled(-image.x, c.selection.w, image.w) as f32,
        scaled(-image.y, c.selection.h, image.h) as f32,
    ];
}

pub(super) fn resume_pin(hwnd: HWND, rect: [i32; 4], dpi: i32, position: ReadingPosition) {
    let [left, top, right, bottom] = rect;
    let Some(w) = right.checked_sub(left).filter(|n| (1..=131072).contains(n)) else {
        return;
    };
    let Some(h) = bottom.checked_sub(top).filter(|n| (1..=131072).contains(n)) else {
        return;
    };
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    let dpi = dpi.clamp(96, 960);
    update(hwnd, |c| {
        c.editor.recognition.review_size = Some([scaled(w, 96, dpi), scaled(h, 96, dpi)]);
    });
    let _ = arrange(hwnd, Some(rect), Some(position.zoom), Some((position, dpi)));
}

pub(super) fn restore(hwnd: HWND) {
    let state = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        let reader = c.editor.recognition.reader.take()?;
        let now = (c.screen, c.editor.pin.long.take());
        // Keep the pin on the current monitor, even if its old display
        // disappeared while the reader was open.
        c.screen = Area {
            x: c.screen.x,
            y: c.screen.y,
            ..reader.prior.0
        };
        c.editor.pin.long = reader.prior.1.map(Box::new);
        Some((c.editor.pin.id, c.screen, now, reader))
    });
    if let Some((id, area, now, reader)) = state
        && !place(hwnd, area)
    {
        update(hwnd, |c| {
            if c.editor.pin.id == id {
                c.screen = now.0;
                c.editor.pin.long = now.1;
                c.editor.recognition.reader = Some(reader);
            }
        });
    }
}

fn resize(hwnd: HWND, suggested: Option<RECT>, scale: Option<i32>) {
    if arrange(hwnd, suggested, scale, None).is_some() {
        scrolled(hwnd);
    }
}

pub(in crate::surface) fn reflow(hwnd: HWND, suggested: Option<RECT>) -> bool {
    let Some(changing) = CANVASES
        .with_borrow(|all| Some(all.get(&hwnd)?.editor.recognition.reader.as_ref()?.changing))
    else {
        return false;
    };
    if !changing {
        resize(hwnd, suggested, None)
    }
    true
}

pub(in crate::surface) fn original_size(hwnd: HWND) -> bool {
    if !CANVASES.with_borrow(|all| {
        all.get(&hwnd)
            .is_some_and(|c| c.editor.recognition.reader.is_some())
    }) {
        return false;
    }
    resize(hwnd, None, Some(100));
    true
}

pub(super) fn scale_menu(hwnd: HWND) {
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    let Some(current) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        (v.visible && v.translated.is_some() && !v.translating && !v.marks.active())
            .then(|| scaled(100, c.pin_view().w, c.selection.w))
    }) else {
        return;
    };
    let choice = unsafe {
        let mut p = POINT::default();
        if GetCursorPos(&mut p) == 0 {
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let plus = format!("＋   {}%", (current + 10).clamp(10, 400));
        let minus = format!("−   {}%", (current - 10).clamp(10, 400));
        for (cmd, caption) in [
            (1, tr("适应宽度")),
            (2, tr("显示整图")),
            (3, "1:1"),
            (4, &plus),
            (5, &minus),
        ] {
            AppendMenuW(menu, MF_STRING, cmd, wide(caption).as_ptr());
        }
        let value = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_WORKAREA,
            p.x,
            p.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        value
    };
    if pin::interactive_id(hwnd) != Some(id) || !session::foreground(hwnd) {
        return;
    }
    let scale = match choice {
        1 => 0,
        2 => -1,
        3 => 100,
        4 => current + 10,
        5 => current - 10,
        _ => return,
    };
    resize(hwnd, None, Some(scale));
}

pub(in crate::surface) fn scrolled(hwnd: HWND) {
    update(hwnd, remember_viewport);
    let index = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        if v.reader.is_none() || !v.visible || v.marks.active() {
            return None;
        }
        let t = v.translated.as_ref()?;
        let image = c.pin_view();
        let index = anchor_index(t, image, c.screen, c.selection)?;
        (t.active != Some(index)).then_some((index, v.mode))
    });
    if let Some((index, mode)) = index {
        if mode == DisplayMode::Compare {
            review::scroll(hwnd, index);
        } else {
            update(hwnd, |c| {
                if let Some(t) = &mut c.editor.recognition.translated {
                    t.active = Some(index);
                }
            });
        }
    }
}

fn anchor_index(
    t: &paragraphs::Translation,
    image: Area,
    window: Area,
    source: Area,
) -> Option<usize> {
    let axis_x = image.h <= window.h && image.w > window.w;
    let (offset, page, span, src) = if axis_x {
        (-image.x, window.w, image.w, source.w)
    } else {
        (-image.y, window.h, image.h, source.h)
    };
    if span <= page {
        return None;
    }
    let at_end = offset + page >= span;
    let anchor = scaled(offset + page / 4, src, span);
    let index = t
        .paragraphs
        .iter()
        .enumerate()
        .filter(|(_, p)| p.bounds.w > 0 && p.bounds.h > 0)
        .min_by_key(|(_, p)| {
            let a = p.bounds;
            let (start, len) = if axis_x { (a.x, a.w) } else { (a.y, a.h) };
            if at_end {
                src - start - len
            } else if offset == 0 {
                start
            } else {
                (start - anchor).max(anchor - start - len).max(0)
            }
        })?
        .0;
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article() -> paragraphs::Translation {
        // Shuffled engine order, varying indents, two prose blocks, three wrapped
        // items and a small status label at the bottom of a portrait screenshot.
        let rows = [
            ("December 20", 78, 142, 470, 49),
            ("New notes", 77, 251, 350, 36),
            ("The first paragraph describes", 77, 366, 706, 37),
            ("a walk through the valley and", 76, 419, 712, 37),
            ("the view of a quiet river from", 73, 472, 660, 37),
            ("the bridge near the fields.", 79, 525, 580, 37),
            ("Another path starts from", 77, 636, 674, 37),
            ("the station and goes uphill.", 78, 689, 610, 37),
            ("• First route over", 112, 795, 600, 37),
            ("the old bridge", 146, 848, 460, 37),
            ("• Second route up", 112, 925, 622, 37),
            ("the green hill", 146, 978, 420, 37),
            ("• Third route across", 112, 1055, 626, 37),
            ("the fields", 146, 1108, 320, 37),
            ("example.test", 0, 1210, 180, 25),
        ];
        let lines = crate::local_ocr::ordered_sample(
            rows.into_iter()
                .rev()
                .map(|(text, x, y, w, h)| crate::local_ocr::Line {
                    text: text.to_owned(),
                    bounds: Some([x, y, x + w, y + h]),
                })
                .collect(),
        );
        let source = lines
            .into_iter()
            .map(|l| {
                let [x, y, r, b] = l.bounds.unwrap().map(|v| v as i32);
                (
                    Area {
                        x,
                        y,
                        w: r - x,
                        h: b - y,
                    },
                    l.text.encode_utf16().collect(),
                )
            })
            .collect();
        paragraphs::Plan::new(source, 0).1
    }

    #[test]
    fn portrait_article_retains_both_paragraphs_and_all_three_wrapped_links() {
        let mut t = article();
        assert_eq!(
            t.paragraphs
                .iter()
                .map(|p| p.lines.len())
                .collect::<Vec<_>>(),
            [1, 1, 4, 2, 2, 2, 2, 1]
        );
        assert_eq!(t.paragraphs[4].source, "• First route over the old bridge");
        assert_eq!(t.paragraphs[6].source, "• Third route across the fields");
        assert!(prefer_comparison(&t, &overlay::Layout::default(), false));
        t.apply((0..8).map(|i| (i, format!("译文 {i}"))).collect());
        let v = View {
            show_translation: true,
            mode: DisplayMode::Compare,
            translated: Some(t),
            ..View::default()
        };
        let all = v.displayed().unwrap();
        assert!(all.contains("译文 4\r\n\r\n译文 5\r\n\r\n译文 6"));
    }

    #[test]
    fn compact_translation_stays_inline_until_content_needs_a_reader() {
        let mut t = article();
        t.paragraphs.truncate(1);
        t.apply(vec![]);
        assert!(prefer_comparison(&t, &overlay::Layout::default(), false));
        t.apply(vec![(0, "日期".to_owned())]);
        let mut layout = overlay::Layout::default();
        layout.visible_count = 1;
        assert!(!prefer_comparison(&t, &layout, false));
        assert!(prefer_comparison(&t, &layout, true));
        layout.overflow_count = 1;
        assert!(prefer_comparison(&t, &layout, false));
    }

    #[test]
    fn mode_toolbar_keeps_a_reachable_reader_and_shared_hit_bounds() {
        let mut v = View {
            visible: true,
            show_translation: true,
            translated: Some(article()),
            result: Some(ResultText {
                text: String::new(),
                lines: vec![],
            }),
            ..View::default()
        };
        for (w, h) in [(20, 12), (105, 44), (320, 220), (560, 760)] {
            let a = Area { x: 0, y: 0, w, h };
            assert!(v.button(a, (2, 2)) == Some(Action::PlainText));
            for (cmd, _, r) in v.controls(a) {
                assert!(r.left >= 0 && r.right <= w && r.top >= 0 && r.bottom <= h);
                assert!(v.button(a, (r.left, r.top)) == Some(cmd));
            }
        }
        v.mode = DisplayMode::Image;
        assert!(v.displayed().unwrap().contains("First route"));
        assert!(v.selected(Action::OriginalImage));
        v.peek = Some(std::time::Instant::now() - std::time::Duration::from_millis(300));
        assert!(v.cancel_peek());
        assert!(v.peek.is_none());
    }
    #[test]
    fn scroll_anchor_reaches_the_last_line_and_zoom_preserves_source_position() {
        let t = article();
        let src = Area {
            x: 0,
            y: 0,
            w: 920,
            h: 1300,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 480,
        };
        let fit = layout(work, 96, src, src, src, Scale::Width);
        let mut image = fit.image;
        assert_eq!(anchor_index(&t, image, fit.pin, src), Some(0));
        image.y = fit.pin.h - image.h;
        assert_eq!(
            anchor_index(&t, image, fit.pin, src),
            Some(t.paragraphs.len() - 1)
        );
        image.y = -135;
        let enlarged = layout(work, 96, fit.pin, src, image, Scale::Percent(100));
        assert_eq!(enlarged.image.w, src.w);
        let back = layout(work, 96, enlarged.pin, src, enlarged.image, Scale::Width);
        assert!((back.image.y - image.y).abs() <= 1);
        let fit_all = layout(work, 96, src, src, image, Scale::Whole);
        assert_eq!(anchor_index(&t, fit_all.image, fit_all.pin, src), None);
    }

    #[test]
    fn returning_from_maximized_preserves_source_pixels_and_keeps_a_visible_anchor() {
        let work = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 960,
        };
        let src = Area {
            x: 0,
            y: 0,
            w: 1024,
            h: 20_000,
        };
        let prev = source_origin(src, [154., 5432.]);
        let p = layout(work, 96, src, src, prev, Scale::Percent(100));
        assert_eq!((p.image.x, p.image.y), (-154, -5432));
        assert!(!outside(
            &p,
            src,
            Area {
                x: 145,
                y: 5200,
                w: 500,
                h: 400
            }
        ));
        assert!(outside(
            &p,
            src,
            Area {
                x: 145,
                y: 7200,
                w: 500,
                h: 400
            }
        ));
        assert!(!outside(&p, src, Area::default()));
        let clipped = source_origin(src, [-200., f32::MAX]);
        let bottom = layout(work, 96, src, src, clipped, Scale::Percent(100));
        assert_eq!((bottom.image.x, bottom.image.y), (0, bottom.pin.h - src.h));
    }

    #[test]
    fn single_reader_remembers_logical_size_and_clamps_after_display_removal() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let pin = Area {
            x: -1620,
            y: -99,
            w: 900,
            h: 1350,
        };
        assert_eq!(window_bounds(work, 96, pin, None), [0, 0, 1080, 790]);
        assert_eq!(
            window_bounds(work, 144, pin, Some([800, 620])),
            [0, 0, 1200, 930]
        );
        assert_eq!(
            window_bounds(work, 192, pin, Some([1600, 900])),
            [0, 0, 1920, 1040]
        );
    }

    #[test]
    fn pin_and_single_window_fit_negative_origins_and_dpi() {
        for (width, height, dpi) in [
            (1920, 1040, 96),
            (1280, 680, 144),
            (720, 960, 120),
            (512, 610, 96),
            (3840, 2080, 192),
        ] {
            let work = RECT {
                left: -width,
                top: -height,
                right: 0,
                bottom: 0,
            };
            for (w, h) in [(920, 1800), (85, 30), (2048, 60000), (12000, 600)] {
                let src = Area { x: 0, y: 0, w, h };
                for scale in [
                    Scale::Width,
                    Scale::Whole,
                    Scale::Percent(100),
                    Scale::Percent(400),
                ] {
                    let pair = layout(work, dpi, src, src, src, scale);
                    let a = pair.pin;
                    let [l, t, r, b] = window_bounds(work, dpi, src, None);
                    assert!(l >= work.left && t >= work.top && r <= 0 && b <= 0);
                    assert!(r > l && b > t);
                    assert!(
                        a.x >= work.left && a.y >= work.top && a.x + a.w <= 0 && a.y + a.h <= 0
                    );
                    assert!(a.w <= pair.image.w && a.h <= pair.image.h);
                    if scale == Scale::Whole {
                        assert_eq!((a.w, a.h), (pair.image.w, pair.image.h))
                    }
                    if scale == Scale::Percent(100) {
                        assert_eq!((pair.image.w, pair.image.h), (w, h))
                    }
                }
            }
        }
    }
}

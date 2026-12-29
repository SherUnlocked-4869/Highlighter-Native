use super::*;

const PAGE: Area = Area {
    x: 0,
    y: 0,
    w: 420,
    h: 600,
};
const VIEWPORT: Area = Area { h: 320, ..PAGE };
const FIRST: Area = Area {
    x: 85,
    y: 96,
    w: 220,
    h: 44,
};

fn sample(rows: &[(Area, &str)]) -> View {
    let lines: Vec<_> = rows
        .iter()
        .map(|&(r, _)| (r, "example".encode_utf16().collect()))
        .collect();
    let (_, mut t) = paragraphs::Plan::new(lines.clone(), 0);
    // Build exactly the requested set of source boxes, independent of the
    // grouping heuristics, including an intentionally overlapping pair.
    t.paragraphs = rows
        .iter()
        .enumerate()
        .map(|(i, (_, translation))| {
            let mut p = paragraphs::Plan::new(vec![lines[i].clone()], 0)
                .1
                .paragraphs
                .remove(0);
            p.lines[0] = i;
            p.translated = translation.encode_utf16().collect();
            p
        })
        .collect();
    View {
        dpi: 96,
        result: Some(ResultText {
            text: String::new(),
            lines,
        }),
        translated: Some(t),
        show_translation: true,
        mode: DisplayMode::Overlay,
        ..View::default()
    }
}

fn draw_page(v: &View, y: i32) -> Canvas {
    let target = Canvas::allocate_dib(VIEWPORT, BitmapSource::Fill(12)).unwrap();
    let source = Canvas::allocate_dib(PAGE, BitmapSource::Fill(12)).unwrap();
    unsafe {
        SetBkMode(target.dc, TRANSPARENT as _);
    }
    paint(
        target.dc,
        VIEWPORT,
        Area { y, ..PAGE },
        PAGE,
        v.result.as_ref().unwrap(),
        v,
        source.dc,
    );
    target
}

#[test]
fn a_hidden_translation_summary_releases_its_exact_area_on_pointer_leave() {
    let mut v = sample(&[(FIRST, "sample")]);
    v.visible = true;
    v.translated.as_mut().unwrap().failed = 1;
    let first = v.hover_change(VIEWPORT, Some((12, 12))).unwrap();
    let summary = first.damage[1].unwrap();
    let p = (summary.left + 4, summary.top + 3);
    assert!(v.button(VIEWPORT, p) == Some(Action::UnshownText));
    assert!(v.hover_change(VIEWPORT, Some(p)).unwrap().damage[1].is_none());
    let last = v.hover_change(VIEWPORT, None).unwrap().damage[1].unwrap();
    assert_eq!(
        (last.top, last.bottom, last.right),
        (summary.top, summary.bottom, summary.right)
    );
    assert!(v.button(VIEWPORT, p).is_none());
}

#[test]
fn paper_and_ink_follow_the_masked_bitmap() {
    for (bg, fg) in [(12, 0xfff8f5), (242, 0x29221c)] {
        let c = Canvas::allocate_dib(PAGE, BitmapSource::Fill(bg)).unwrap();
        unsafe {
            SetPixelV(c.dc, FIRST.x, FIRST.y, 0x009933);
            SetPixelV(c.dc, FIRST.x + FIRST.w / 2, FIRST.y, 0xff0000);
        }
        let ink = ink::Ink::sample(c.dc, FIRST);
        assert_eq!(ink.background, u32::from(bg) * 0x010101);
        assert_eq!(ink.foreground, fg);
        assert!(!ink.link);
    }
}

#[test]
fn blue_text_survives_rescans_without_classifying_blue_paper() {
    let c = Canvas::allocate_dib(PAGE, BitmapSource::Fill(12)).unwrap();
    let second = Area { y: 205, ..FIRST };
    let fill = |r: Area, color| unsafe {
        SetDCBrushColor(c.dc, color);
        FillRect(c.dc, &bounds(PAGE, PAGE, r), GetStockObject(DC_BRUSH));
    };
    let stripe = |r: Area| Area {
        y: r.y + r.h / 4,
        h: r.h / 4,
        ..r
    };
    fill(stripe(FIRST), 0xf89344);
    fill(second, 0xf89344);
    fill(stripe(second), 0xffffff);
    let mut v = sample(&[(FIRST, "链接"), (second, "标签")]);
    let paragraphs = &mut v.translated.as_mut().unwrap().paragraphs;
    let layout = v.layout.get_mut();
    assert!(layout.is_link(c.dc, &paragraphs[0]));
    assert!(!layout.is_link(c.dc, &paragraphs[1]));
    paragraphs.swap(0, 1);
    assert!(!layout.is_link(null_mut(), &paragraphs[0]));
    assert!(layout.is_link(null_mut(), &paragraphs[1]));
}

#[test]
fn prose_sizes_use_the_same_median_even_when_scrolling() {
    let v = sample(&[
        (Area { h: 30, ..FIRST }, "一"),
        (
            Area {
                y: 175,
                h: 40,
                ..FIRST
            },
            "二",
        ),
        (
            Area {
                y: 445,
                h: 35,
                ..FIRST
            },
            "",
        ),
    ]);
    let paragraphs = &v.translated.as_ref().unwrap().paragraphs;
    let fonts = Fonts::new(TRANSLATION);
    for y in [0, -280] {
        let image = Area { y, ..PAGE };
        let common = body_pitch(paragraphs, v.result.as_ref().unwrap(), image, PAGE);
        assert_eq!(common, Some(35));
        for p in paragraphs {
            let sizes = font_range(&fonts, p, bounds(image, PAGE, p.bounds), common);
            assert_eq!(sizes, 1..4);
        }
    }
}

#[test]
fn only_visible_nonempty_translations_count_and_only_overflow_has_a_tag() {
    let second = Area { y: 175, ..FIRST };
    let third = Area { y: 245, ..FIRST };
    let fourth = Area { y: 445, ..FIRST };
    let long = "过长译文".repeat(200);
    let v = sample(&[
        (FIRST, "第一段"),
        (second, &long),
        (third, ""),
        (fourth, &long),
    ]);
    let _page = draw_page(&v, 0);
    {
        let layout = v.layout.borrow();
        assert_eq!(
            (layout.visible_count, layout.overflow_count, layout.overflow),
            (2, 1, Some(1))
        );
        assert!(layout.slots[0].fit.is_some());
        assert!(layout.slots[0].tag.is_none());
        let tag = layout.slots[1].tag.unwrap();
        assert_eq!(
            hit(VIEWPORT, PAGE, PAGE, &v, (tag.left + 2, tag.top + 2), false),
            Some(1)
        );
        assert!(layout.slots[2..].iter().all(|s| s.tag.is_none()));
    }
    assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 111), false), None);
    assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 111), true), Some(0));
    assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 189), false), Some(1));
    let _page = draw_page(&v, -280);
    let layout = v.layout.borrow();
    assert_eq!(
        (layout.visible_count, layout.overflow_count, layout.overflow),
        (1, 1, Some(3))
    );
}

#[test]
fn skipping_removes_fitted_text_and_overflow_tags_until_restored() {
    let long = "过长译文".repeat(200);
    let mut v = sample(&[(FIRST, "第一段"), (Area { y: 175, ..FIRST }, &long)]);
    for skipped in [false, true, false] {
        v.translated.as_mut().unwrap().set_skipped(&[0, 1], skipped);
        let page = draw_page(&v, 0);
        let layout = v.layout.borrow();
        assert_eq!(layout.visible_count, if skipped { 0 } else { 2 });
        assert_eq!(layout.overflow_count, usize::from(!skipped));
        assert_eq!(layout.slots[0].fit.is_some(), !skipped);
        assert_eq!(layout.slots[1].tag.is_some(), !skipped);
        assert_eq!(
            hit(VIEWPORT, PAGE, PAGE, &v, (100, 189), false),
            (!skipped).then_some(1)
        );
        if skipped {
            assert_eq!(unsafe { GetPixel(page.dc, 100, 111) }, 0x0c0c0c);
            assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 111), true), Some(0));
        }
    }
}

#[test]
fn collision_keeps_source_and_compare_only_frames_the_selected_block() {
    let mut v = sample(&[(FIRST, "一"), (Area { y: 125, ..FIRST }, "二")]);
    let overlay = draw_page(&v, 0);
    assert_eq!(v.layout.borrow().overflow_count, 2);
    assert_eq!(unsafe { GetPixel(overlay.dc, 100, 111) }, 0x0c0c0c);
    v.translated.as_mut().unwrap().set_skipped(&[0], true);
    let _page = draw_page(&v, 0);
    assert_eq!(v.layout.borrow().overflow, Some(1));
    assert_eq!(v.layout.borrow().overflow_count, 1);
    v.mode = DisplayMode::Compare;
    v.translated.as_mut().unwrap().active = Some(1);
    let compare = draw_page(&v, 0);
    assert_eq!(v.layout.borrow().overflow_count, 0);
    assert_eq!(unsafe { GetPixel(compare.dc, 84, 111) }, 0x0c0c0c);
    assert_eq!(unsafe { GetPixel(compare.dc, 84, 146) }, 0xe58616);
    assert_eq!(unsafe { GetPixel(compare.dc, 100, 146) }, 0x0c0c0c);
    assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 146), false), Some(1));
    v.mode = DisplayMode::Image;
    assert_eq!(hit(VIEWPORT, PAGE, PAGE, &v, (100, 146), true), None);
}

#[test]
fn dpi_change_remeasures_and_never_forces_a_small_font() {
    let mut v = sample(&[(
        Area {
            x: 0,
            y: 0,
            w: 420,
            h: 22,
        },
        "字",
    )]);
    let screen = Area { h: 22, ..VIEWPORT };
    let target = Canvas::allocate_dib(screen, BitmapSource::Fill(12)).unwrap();
    for (dpi, expected) in [(96, 0), (192, 1), (96, 0)] {
        v.dpi = dpi;
        paint(
            target.dc,
            screen,
            PAGE,
            PAGE,
            v.result.as_ref().unwrap(),
            &v,
            target.dc,
        );
        assert_eq!(v.layout.borrow().overflow_count, expected);
        assert!(v.layout.borrow().slots[0].tag.is_none());
        assert_eq!(
            hit(screen, PAGE, PAGE, &v, (20, 5), false),
            (expected == 1).then_some(0)
        );
    }
}

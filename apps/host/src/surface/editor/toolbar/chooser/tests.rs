use super::*;
use platform_win::appearance::{Tones, ToolbarTheme};

fn canvas(w: i32, h: i32, dpi: i32) -> Canvas {
    let mut c = Canvas::allocate_dib(
        Area {
            x: -w,
            y: -150,
            w,
            h,
        },
        BitmapSource::Fill(229),
    )
    .unwrap();
    c.editing = true;
    c.selection = Area {
        x: w / 5,
        y: h / 4,
        w: w * 3 / 5,
        h: h / 2,
    };
    c.editor.simple_toolbar = true;
    c.editor.show_picker = true;
    c.editor.strip_dpi = dpi;
    c.editor.toolbar_theme = ToolbarTheme::new(Tones::resolve(false, 0x155fb0), 12, false);
    c
}

fn point(r: Area) -> Pt {
    (r.x + r.w / 2, r.y + r.h / 2)
}
fn overlaps(a: Area, b: Area) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

#[test]
fn closing_a_menu_never_passes_a_double_click_to_the_canvas_or_blocks_the_next_click() {
    let mut c = canvas(1280, 800, 96);
    c.editor.tool = Tool::Watermark;
    assert!(watermark::bounds(&c).is_some());
    c.editor.chooser = Some(Box::new(Panel::new(&c, Action::More, false).unwrap()));
    assert!(watermark::bounds(&c).is_none());
    assert!(!c.editor.swallow_menu_click(WM_LBUTTONDOWN));
    c.editor.chooser = None;
    c.editor.swallow_up = true;
    assert!(c.editor.swallow_menu_click(WM_LBUTTONUP));
    assert!(c.editor.swallow_menu_click(WM_LBUTTONDBLCLK));
    assert!(c.editor.swallow_menu_click(WM_LBUTTONUP));
    assert!(!c.editor.swallow_menu_click(WM_LBUTTONDOWN));
    assert!(!c.editor.swallow_menu_click(WM_LBUTTONUP));
    assert!(watermark::bounds(&c).is_some());
}

#[test]
fn toolbar_navigation_is_explicit_and_yields_to_other_input_modes() {
    let mut c = canvas(1280, 720, 96);
    assert!(c.can_focus_toolbar());
    let strip = c.strip();
    let keys = strip
        .items
        .iter()
        .map(|&(a, _, r)| {
            (
                a,
                Area {
                    x: r.left,
                    y: r.top,
                    w: r.right - r.left,
                    h: r.bottom - r.top,
                },
            )
        })
        .collect::<Vec<_>>();
    let first = next(&keys, None, VK_TAB, false);
    assert!(first == Some(Action::Pick(Tool::Box)));
    assert!(next(&keys, first, VK_RIGHT, false) == Some(Action::Pick(Tool::Arrow)));
    assert!(next(&keys, first, VK_TAB, true) == Some(Action::Close));
    assert!(next(&keys, Some(Action::Close), VK_LEFT, false) == Some(Action::Copy));
    c.editing = false;
    assert!(!c.can_focus_toolbar());
    c.editing = true;
    c.editor.tool = Tool::Text;
    c.editor.text_origin = Some((2, 2));
    assert!(!c.can_focus_toolbar());
    c.editor.tool = Tool::Select;
    c.editor.composing = true;
    assert!(!c.can_focus_toolbar());
    c.editor.composing = false;
    c.switch_probe(Action::Sample);
    assert!(!c.can_focus_toolbar());
    c.editor.sampling = None;
    c.editor.auto_action = Some(Action::ImageTranslate);
    assert!(!c.can_focus_toolbar());
    c.editor.auto_action = None;
    c.editor.whiteboard = true;
    assert!(!c.can_focus_toolbar());
    c.editor.whiteboard = false;
    c.editor.simple_toolbar = false;
    assert!(!c.can_focus_toolbar());
}

#[test]
fn narrow_tabs_and_cross_group_search_have_stationary_controls() {
    let c = canvas(390, 715, 96);
    let mut p = Panel::new(&c, Action::More, false).unwrap();
    let original = p.cell(Key::Search);
    let slot = p.cell(Key::Slot(1));
    assert!(p.cell(Key::Run(Action::Pdf)).is_none());
    for i in 0..3 {
        p.choose(Key::Tab(i));
        assert_eq!(p.cell(Key::Search), original);
        assert_eq!(p.cell(Key::Slot(1)), slot);
    }
    p.choose(Key::Tab(0));
    for u in "pdf".encode_utf16() {
        p.character(u);
    }
    assert!(p.cell(Key::Run(Action::Pdf)).is_some());
    assert_eq!(p.cell(Key::Search), original);
    assert_eq!(p.cell(Key::Slot(1)), slot);
    assert!(matches!(p.key(VK_RETURN, false, true), Effect::Stay));
    p.character(1);
    for u in "🖊".encode_utf16() {
        p.character(u);
    }
    assert_eq!(p.query, "🖊");
    p.character(8);
    assert!(p.query.is_empty());
    assert_eq!(p.cell(Key::Search), original);
}

#[test]
fn typing_filters_across_languages_without_running_the_first_match() {
    let c = canvas(1280, 720, 96);
    let mut p = Panel::new(&c, Action::More, false).unwrap();
    let original = p.cell(Key::Search);
    for (query, expected) in [
        ("打码", Action::Pick(Tool::Mosaic)),
        ("MARKDOWN", Action::ConvertMenu),
        ("圖片翻譯", Action::ImageTranslate),
        ("图片翻译", Action::ImageTranslate),
        ("F2", Action::Pick(Tool::Pen)),
        ("QR", Action::Qr),
        ("pdf", Action::Pdf),
    ] {
        p.character(1);
        for unit in query.encode_utf16() {
            p.character(unit);
        }
        assert!(p.focus == Some(Key::Search));
        assert_eq!(p.cell(Key::Search), original);
        assert!(p.cell(Key::Run(expected)).is_some(), "{query}");
        assert!(matches!(p.key(VK_RETURN, false, true), Effect::Stay));
        assert!(p.focus == Some(Key::Search));
        p.key(VK_DOWN, false, true);
        assert!(matches!(p.focus, Some(Key::Run(_))));
        assert!(matches!(p.key(VK_RETURN, false, false), Effect::Stay));
    }
    assert!(matches!(
        p.key(VK_RETURN, false, true),
        Effect::Execute(Action::Pdf)
    ));
    assert!(matches!(p.key(VK_ESCAPE, false, true), Effect::Stay));
    assert!(p.query.is_empty());
    assert!(matches!(p.key(VK_ESCAPE, false, true), Effect::Close(true)));
    assert!(!c.editor.marked());
    assert!(c.caption.is_empty());
}

#[test]
fn nested_pages_restore_invoker_and_pin_choices_never_run_commands() {
    let c = canvas(1270, 800, 96);
    let mut p = Panel::new(&c, Action::More, false).unwrap();
    for key in [
        Key::Run(Action::ConvertMenu),
        Key::Run(Action::Arrange),
        Key::Slot(0),
        Key::Slot(1),
        Key::Help,
    ] {
        assert!(matches!(p.choose(key), Effect::Stay));
        assert!(p.page != Page::More);
        if let Key::Slot(n) = key {
            for extra in [
                Extra::Translate,
                Extra::ImageTranslate,
                Extra::RegionVideo,
                Extra::Pdf,
            ] {
                let result = p.choose(Key::Assign(Some(extra)));
                assert!(matches!(result,Effect::Save(_,slots) if slots.get(n)==Some(extra)));
            }
        } else if key == Key::Run(Action::ConvertMenu) {
            for html in [false, true] {
                let action = Action::Convert(html);
                let cell = p.cells.iter().find(|v| v.key == Key::Run(action)).unwrap();
                assert!(cell.text.contains("确认后发送图片"));
            }
        }
        assert!(matches!(p.key(VK_ESCAPE, false, true), Effect::Stay));
        assert!(p.page == Page::More && p.focus == Some(key));
    }
    assert!(c.editor.pinned_tools == Slots::default());
}

#[test]
fn a_click_requires_a_matching_press_capture_and_release() {
    let c = canvas(1280, 800, 96);
    let mut p = Panel::new(&c, Action::More, false).unwrap();
    let at = point(p.cell(Key::Run(Action::ImageTranslate)).unwrap());
    let other = point(p.cell(Key::Run(Action::RecordRegion)).unwrap());
    for msg in [WM_LBUTTONDBLCLK, WM_MOUSEMOVE, WM_LBUTTONUP] {
        assert!(matches!(p.pointer(msg, 0, at, true), Effect::Stay));
    }
    assert!(matches!(
        p.pointer(WM_LBUTTONDOWN, 0, at, false),
        Effect::Stay
    ));
    assert!(matches!(
        p.pointer(WM_LBUTTONUP, 0, at, false),
        Effect::Stay
    ));
    p.pointer(WM_LBUTTONDOWN, 0, at, false);
    assert!(matches!(
        p.pointer(WM_LBUTTONUP, 0, other, true),
        Effect::Stay
    ));
    p.pointer(WM_LBUTTONDOWN, 0, at, false);
    assert!(matches!(
        p.pointer(WM_LBUTTONUP, 0, at, true),
        Effect::Execute(Action::ImageTranslate)
    ));
    assert!(matches!(
        p.pointer(WM_LBUTTONDOWN, 0, (0, 0), false),
        Effect::Close(false)
    ));
}

fn verify(p: &Panel) {
    let r = p.area;
    let s = p.source;
    let damage = p.damage();
    assert!(damage.x >= 0 && damage.y >= 0);
    assert!(damage.x + damage.w <= s.screen.w && damage.y + damage.h <= s.screen.h);
    assert!(!overlaps(damage, s.anchor));
    assert!(
        r.x >= 0 && r.y >= 0 && r.x + r.w <= s.screen.w && r.y + r.h <= s.screen.h,
        "{r:?} {:?}",
        s.screen
    );
    assert!(!overlaps(r, s.anchor));
    for (n, cell) in p.cells.iter().enumerate() {
        let a = cell.rect;
        assert!(
            a.x >= r.x
                && a.y >= r.y
                && a.x + a.w <= r.x + r.w
                && a.y + a.h <= r.y + r.h
                && a.w > 0
                && a.h > 0
        );
        if cell.key.interactive() {
            assert!(p.hit(point(a)) == Some(cell.key), "{}", cell.text);
        }
        for item in &p.cells[..n] {
            assert!(!overlaps(item.rect, a), "{} and {}", item.text, cell.text);
        }
    }
}

#[test]
fn pages_stay_on_screen_clear_their_trigger_and_reach_all_commands() {
    let mut c = canvas(640, 480, 96);
    let mut count = 0;
    for (w, h) in [
        (320, 640),
        (390, 844),
        (480, 250),
        (640, 480),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (3840, 2160),
    ] {
        c.screen = Area { x: -w, y: -h, w, h };
        for dpi in [96, 120, 144, 168, 192] {
            c.editor.strip_dpi = dpi;
            for (x, y, cw, ch) in [
                (0, 0, w, h),
                (12, 12, 50, 50),
                (w - 111, h - 84, 95, 76),
                (w / 3, h / 3, w / 3, h / 3),
                (12, 12, 64, h - 24),
            ] {
                c.selection = Area { x, y, w: cw, h: ch };
                for tool in [Tool::Select, Tool::Box, Tool::Arrow, Tool::Highlight] {
                    c.editor.tool = tool;
                    let strip = c.strip();
                    for &(trigger, _, _) in &strip.items {
                        if !matches!(trigger, Action::More | Action::Options(_)) {
                            continue;
                        }
                        let Some(mut panel) = Panel::new(&c, trigger, false) else {
                            assert!(w <= 640 || h <= 480);
                            continue;
                        };
                        verify(&panel);
                        count += 1;
                        if trigger != Action::More {
                            continue;
                        }
                        let tabs = if panel.cell(Key::Tab(0)).is_some() {
                            3
                        } else {
                            1
                        };
                        let mut actions = Vec::new();
                        for t in 0..tabs {
                            panel.choose(Key::Tab(t));
                            loop {
                                verify(&panel);
                                actions.extend(panel.cells.iter().filter_map(|v| match v.key {
                                    Key::Run(a) => Some(a),
                                    _ => None,
                                }));
                                if panel.offset == panel.limit {
                                    break;
                                }
                                panel.choose(Key::Next);
                            }
                        }
                        for &(a, label) in &strip.overflow {
                            assert!(actions.contains(&a), "{w}x{h} {dpi} {label}");
                        }
                        for k in [
                            Key::Slot(0),
                            Key::Slot(1),
                            Key::Help,
                            Key::Run(Action::ConvertMenu),
                            Key::Run(Action::Arrange),
                        ] {
                            panel.choose(k);
                            verify(&panel);
                            panel.choose(Key::Back);
                        }
                    }
                }
            }
        }
    }
    assert!(count > 950, "{count}");
}

#[test]
fn pin_options_ignore_the_opening_release_and_require_a_new_click() {
    let mut c = canvas(1920, 1080, 96);
    for simple in [true, false] {
        c.editor.simple_toolbar = simple;
        for dpi in [96, 120, 144, 168, 192, 240] {
            c.editor.strip_dpi = dpi;
            let mut panel = Panel::new(&c, Action::Pin, false).unwrap();
            verify(&panel);
            assert!(panel.page == Page::PinOutput);
            assert!(panel.cell(Key::Search).is_none());
            assert!(panel.cell(Key::Slot(0)).is_none());
            // Holding Pin fires a timer, so the release may land anywhere.
            let at = point(panel.cell(Key::Run(Action::PinCopy)).unwrap());
            for msg in [WM_LBUTTONUP, WM_RBUTTONUP, WM_LBUTTONDBLCLK] {
                assert!(matches!(panel.pointer(msg, 0, at, true), Effect::Stay));
            }
            let mut bottom = panel.area.y;
            for &(action, _) in PIN_OUTPUT {
                let rect = panel.cell(Key::Run(action)).unwrap();
                assert!(rect.y >= bottom);
                bottom = rect.y + rect.h;
                let at = point(rect);
                panel.pointer(WM_LBUTTONDOWN, 0, at, false);
                assert!(matches!(
                    panel.pointer(WM_LBUTTONUP, 0, at, true),
                    Effect::Execute(a) if a == action
                ));
            }
            assert!(matches!(
                panel.key(VK_ESCAPE, false, true),
                Effect::Close(true)
            ));
        }
    }
}

#[test]
fn full_capture_more_uses_the_strip_commands_without_direct_mode_controls() {
    let mut c = canvas(1280, 800, 96);
    c.editor.simple_toolbar = false;
    for (w, h, dpi) in [
        (1920, 1080, 96),
        (1280, 720, 120),
        (1280, 800, 144),
        (950, 600, 168),
        (640, 480, 96),
    ] {
        c.screen = Area { x: -w, y: -h, w, h };
        c.selection = Area {
            x: w / 6,
            y: h / 6,
            w: w * 2 / 3,
            h: h / 2,
        };
        c.editor.strip_dpi = dpi;
        let bar = c.strip();
        let mut panel = Panel::new(&c, Action::More, false).unwrap();
        assert!(panel.cell(Key::Slot(0)).is_none());
        assert!(panel.cell(Key::Reset).is_none());
        assert!(panel.cell(Key::Help).is_none());
        let mut actions = Vec::new();
        loop {
            verify(&panel);
            actions.extend(panel.cells.iter().filter_map(|cell| match cell.key {
                Key::Run(action) => Some(action),
                _ => None,
            }));
            if panel.offset == panel.limit {
                break;
            }
            panel.choose(Key::Next);
        }
        for &(action, label) in &bar.overflow {
            assert!(
                actions.contains(&action),
                "{label} missing at {w}x{h} {dpi}"
            );
        }
        let menu = Key::Run(Action::ConvertMenu);
        panel.choose(menu);
        assert!(panel.cell(Key::Run(Action::Document)).is_none());
        assert!(panel.cell(Key::Run(Action::Convert(false))).is_some());
        panel.choose(Key::Back);
        for unit in "ocr".encode_utf16() {
            panel.character(unit);
        }
        assert!(panel.cell(Key::Run(Action::Recognize)).is_some());
        assert!(matches!(
            panel.choose(Key::Run(Action::Recognize)),
            Effect::Execute(Action::Recognize)
        ));
    }
    c.editor.whiteboard = true;
    assert!(Panel::new(&c, Action::More, false).is_none());
    c.editor.whiteboard = false;
    c.editor.auto_action = Some(Action::Ocr);
    assert!(Panel::new(&c, Action::More, false).is_none());
}

#[test]
fn short_screen_retains_measure_and_search_does_not_move_the_pins() {
    let mut c = canvas(1090, 710, 96);
    c.selection = Area {
        x: 181,
        y: 101,
        w: 726,
        h: 355,
    };
    let mut panel = Panel::new(&c, Action::More, false).unwrap();
    assert!(panel.cell(Key::Run(Action::Measure)).is_some());
    assert!(!overlaps(panel.damage(), panel.source.strip));
    assert!(panel.cell(Key::Next).is_none());
    let anchors = |p: &Panel| (p.area, p.cell(Key::Search), p.cell(Key::Slot(0)));
    let initial = anchors(&panel);
    for query in ["ocr", "no-such-tool", "图片", "F2", ""] {
        panel.query = query.into();
        panel.filter();
        verify(&panel);
        assert_eq!(anchors(&panel), initial);
        if let Some(item) = panel.first() {
            assert_eq!(
                panel.cell(item).unwrap().x,
                panel.cell(Key::Search).unwrap().x
            );
        }
    }
}

#[test]
fn clipped_repaint_restores_the_flyout_shadow_and_toolbar_after_close() {
    let (w, h) = (1280, 800);
    let mut c = canvas(w, h, 120);
    let (bitmap, bits) = unsafe { platform_win::MemoryBitmap::dib32(c.dc, w, h) }.unwrap();
    let dc = bitmap.dc();
    let paint = |c: &mut Canvas, area: Area| unsafe {
        let r = RECT {
            left: area.x,
            top: area.y,
            right: area.x + area.w,
            bottom: area.y + area.h,
        };
        let saved = SaveDC(dc);
        assert_ne!(saved, 0);
        assert!(IntersectClipRect(dc, r.left, r.top, r.right, r.bottom) > 1);
        c.paint_layers(null_mut(), dc, r);
        assert_ne!(RestoreDC(dc, saved), 0);
        assert_ne!(GdiFlush(), 0);
        std::slice::from_raw_parts(bits, (w * h) as usize)
            .iter()
            .map(|v| v & 0xffffff)
            .collect::<Vec<_>>()
    };
    let full = Area { x: 0, y: 0, w, h };
    let before = paint(&mut c, full);
    let p = Panel::new(&c, Action::More, false).unwrap();
    let (damage, trigger) = (p.damage(), p.source.anchor);
    let row = p.cell(Key::Run(Action::Recognize)).unwrap();
    c.editor.chooser = Some(Box::new(p));
    let opened = paint(&mut c, full);
    assert!(opened != before);
    c.editor.chooser.as_mut().unwrap().hover = Some(Key::Run(Action::Recognize));
    let partial = paint(&mut c, row);
    assert!(partial != opened);
    assert!(partial == paint(&mut c, full));
    c.editor.chooser = None;
    paint(&mut c, damage);
    let closed = paint(&mut c, trigger);
    assert_eq!(closed.iter().zip(&before).position(|(x, y)| x != y), None);
}

#[test]
#[cfg(feature = "ui-test-fixtures")]
fn translated_menus_preserve_transfer_labels_and_system_contrast() {
    use platform_win::locale::{Language, with_test_language};
    let mut c = canvas(1920, 1200, 120);
    c.editor.tool = Tool::Select;
    for language in Language::ALL {
        with_test_language(language, || {
            for dpi in [96, 120, 144, 168, 192] {
                c.editor.strip_dpi = dpi;
                let tones = Tones::sample_contrast(dpi == 144);
                c.editor.toolbar_theme =
                    ToolbarTheme::new(tones, if dpi == 168 { 0 } else { 10 }, false);
                let mut panel = Panel::new(&c, Action::More, false).unwrap();
                verify(&panel);
                let s = panel.source;
                let label = Text::new(c.dc, s.scale(13));
                let check_labels = |p: &Panel| {
                    for cell in &p.cells {
                        if matches!(
                            cell.key,
                            Key::Run(
                                Action::ImageTranslate | Action::Translate | Action::Convert(_)
                            )
                        ) {
                            let width = label.measure(&wide(&cell.text)).unwrap().cx;
                            let room = cell.rect.w - s.scale(34) - s.scale(7);
                            assert!(
                                width <= room,
                                "{dpi} {language:?}: {} ({width} > {room})",
                                cell.text
                            );
                        }
                    }
                };
                check_labels(&panel);
                let reset = panel.cell(Key::Reset).unwrap();
                assert_eq!(panel.cursor(point(reset), &c.editor), IDC_ARROW);
                let search = panel.cell(Key::Search).unwrap();
                let inside = (search.x + search.w / 2, search.y + 2);
                let outside = (inside.0, panel.area.y - 1);
                let background = RECT {
                    left: 0,
                    top: 0,
                    right: c.screen.w,
                    bottom: c.screen.h,
                };
                round(c.dc, background, 0x797979, 0x797979, 0);
                let previous = unsafe { GetPixel(c.dc, outside.0, outside.1) };
                panel.paint(c.dc, &c.editor);
                assert_eq!(unsafe { GetPixel(c.dc, outside.0, outside.1) }, previous);
                assert_eq!(
                    unsafe { GetPixel(c.dc, inside.0, inside.1) },
                    colorref(tones.raised)
                );
                if language == Language::English && dpi == 144 {
                    let area = panel.damage();
                    crate::surface::paint_sample(
                        "high-contrast-menu",
                        area.w,
                        area.h,
                        |dc| unsafe {
                            BitBlt(dc, 0, 0, area.w, area.h, c.dc, area.x, area.y, SRCCOPY);
                        },
                    );
                }
                panel.choose(Key::Run(Action::ConvertMenu));
                check_labels(&panel);
                panel.choose(Key::Back);
                c.editor.chooser = Some(Box::new(panel));
                let caret = c.search_caret().unwrap();
                assert_eq!(caret.left, search.x + s.scale(SEARCH_INSET));
                assert!(caret.right > caret.left && caret.bottom > caret.top);
                c.editor.chooser = None;
            }
        });
    }
}

#[test]
fn native_capture_bar_and_flyout_do_not_change_exported_pixels() {
    for (name, w, h, dpi, tool, menu, dark) in [
        ("direct", 900, 510, 96, Tool::Select, None, false),
        ("pin-options", 900, 510, 96, Tool::Select, Some(Action::Pin), false),
        ("direct-arrow", 1000, 638, 120, Tool::Arrow, None, false),
        (
            "full-more",
            1280,
            800,
            120,
            Tool::Select,
            Some(Action::More),
            false,
        ),
        (
            "compact-more",
            1600,
            1130,
            144,
            Tool::Pen,
            Some(Action::More),
            true,
        ),
        (
            "filtered-more",
            1024,
            720,
            120,
            Tool::Select,
            Some(Action::More),
            false,
        ),
        (
            "direct-more",
            1090,
            710,
            96,
            Tool::Select,
            Some(Action::More),
            false,
        ),
        (
            "direct-pins",
            1120,
            740,
            120,
            Tool::Arrow,
            Some(Action::More),
            true,
        ),
        (
            "direct-narrow",
            390,
            715,
            96,
            Tool::Select,
            Some(Action::More),
            true,
        ),
        (
            "direct-ends",
            1000,
            600,
            120,
            Tool::Arrow,
            Some(Action::Options(Choices::Ends)),
            false,
        ),
    ] {
        let mut c = canvas(w, h, dpi);
        let compact = name == "compact-more";
        let accent = if compact { 0x9972de } else { 0x146bb8 };
        c.editor.toolbar_theme = ToolbarTheme::new(Tones::resolve(dark, accent), 12, compact);
        c.editor.simple_toolbar = name != "full-more";
        if compact {
            c.editor.pinned_tools = Slots::default().replace(0, Some(Extra::Table)).unwrap();
        }
        c.editor.tool = tool;
        c.selection = Area {
            x: w / 6,
            y: h / 7,
            w: w * 2 / 3,
            h: h / 2,
        };
        let a = c.selection;
        // No window or clipboard. The preview bitmap is a synthetic card.
        round(
            c.dc,
            RECT {
                left: a.x,
                top: a.y,
                right: a.x + a.w,
                bottom: a.y + a.h,
            },
            colorref(0xf7fafc),
            colorref(0xe2eaf3),
            0,
        );
        for i in 0..5 {
            let x = a.x + 28;
            let y = a.y + 29 + i * 33;
            let color = colorref(if i == 0 { 0x347cba } else { 0xcadce8 });
            round(
                c.dc,
                RECT {
                    left: x,
                    top: y,
                    right: x + a.w * (4 + i % 3) / 9,
                    bottom: y + 12,
                },
                color,
                color,
                10,
            );
        }
        if tool == Tool::Arrow {
            c.editor.begin((a.x + a.w - 70, a.y + a.h - 60));
            c.editor.extend((a.x + a.w / 2, a.y + 100), true);
        }
        let pixels = |c: &Canvas| {
            dib::Packed::render(c)
                .unwrap()
                .inspect(|data| data.to_vec())
                .unwrap()
        };
        let before = pixels(&c);
        if let Some(a) = menu {
            let mut p = Panel::new(&c, a, false).unwrap();
            if name == "direct-pins" {
                p.choose(Key::Slot(0));
            } else if name == "filtered-more" {
                for unit in "OCR".encode_utf16() {
                    p.character(unit);
                }
                p.key(VK_DOWN, false, true);
            } else if compact || name == "full-more" {
                p.hover = Some(Key::Run(Action::Recognize));
            } else if name == "pin-options" {
                p.hover = Some(Key::Run(Action::PinCopy));
            }
            c.editor.chooser = Some(Box::new(p));
        }
        crate::surface::paint_sample(name, w, h, |dc| {
            c.paint_layers(
                null_mut(),
                dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
            );
            if let Some(p) = &c.editor.chooser {
                let x = p.area.x + p.area.w / 2;
                let y = p.area.y + px(3, p.source.dpi);
                assert_eq!(
                    unsafe { GetPixel(dc, x, y) },
                    colorref(c.editor.toolbar_theme.tones.surface)
                );
            }
        });
        assert!(pixels(&c) == before);
    }
}

// Opt-in Release sample for the same synthetic capture on both revisions.
// These are GDI costs, without a product window or display presentation.
#[test]
#[ignore = "Release CPU and offscreen GDI timing, no elapsed-time assertion"]
fn capture_menu_paint_times() {
    fn samples(dpi: i32, phase: &str, mut draw: impl FnMut(usize)) {
        let mut us = Vec::with_capacity(65);
        for i in 0..65 {
            let start = std::time::Instant::now();
            draw(i);
            assert_ne!(unsafe { GdiFlush() }, 0);
            us.push(start.elapsed().as_micros());
        }
        let first = us.remove(0);
        us.sort_unstable();
        eprintln!("toolbar_us,{dpi},{phase},{first},{},{}", us[32], us[60]);
    }
    let target = canvas(1920, 1080, 96);
    let dc = target.dc;
    for dpi in [96, 120, 144, 192] {
        let mut c = canvas(1920, 1080, dpi);
        c.editor.tool = Tool::Select;
        samples(dpi, "strip", |_| c.toolbar(dc));
        samples(dpi, "open", |_| {
            Panel::new(&c, Action::More, false)
                .unwrap()
                .paint(dc, &c.editor)
        });
        let mut panel = Panel::new(&c, Action::More, false).unwrap();
        let mut rows = panel
            .cells
            .iter()
            .filter(|cell| matches!(cell.key, Key::Run(_)));
        let a = rows.next().unwrap();
        let b = rows.next().unwrap();
        let keys = [a.key, b.key];
        let r = a.rect;
        let bottom = b.rect.y + b.rect.h;
        samples(dpi, "hover", |i| unsafe {
            let saved = SaveDC(dc);
            assert_ne!(saved, 0);
            assert!(IntersectClipRect(dc, r.x, r.y, r.x + r.w, bottom) > 1);
            panel.hover = Some(keys[i % 2]);
            panel.paint(dc, &c.editor);
            assert_ne!(RestoreDC(dc, saved), 0);
        });
    }
}

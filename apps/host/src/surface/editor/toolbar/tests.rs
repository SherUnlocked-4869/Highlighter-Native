use super::*;
use platform_win::appearance::{Tones, ToolbarTheme};

#[test]
fn rounded_controls_blend_symmetrically_and_survive_partial_paint() {
    let pixel = |dc, x, y| unsafe { GetPixel(dc, x, y) };
    let r = RECT {
        left: 9,
        top: 11,
        right: 186,
        bottom: 152,
    };
    let background = 0xebebeb;
    let cases = [96, 120, 144, 168, 192, 240, 480]
        .into_iter()
        .map(|dpi| (dpi, 18))
        .chain([(480, 24)]); // 12 DIP radius at the maximum toolbar scale.
    for (dpi, dip) in cases {
        for (fill, edge) in [(0x342318, 0x8c745a), (0xede2ae, 0xede2ae), (0xffffff, 0)] {
            let full = canvas();
            let diameter = px(dip, dpi);
            assert!(diameter < (r.right - r.left).min(r.bottom - r.top));
            round(full.dc, r, fill, edge, diameter);
            assert_eq!(pixel(full.dc, r.left - 1, r.top + 20), background);
            assert_eq!(pixel(full.dc, r.right, r.bottom - 20), background);
            assert_eq!(pixel(full.dc, r.left, r.top), background);
            let center = (r.left + r.right) / 2;
            assert_eq!(pixel(full.dc, center, r.top), edge);
            assert_eq!(pixel(full.dc, center, r.top + 1), fill);
            let tile = canvas();
            let x0 = r.left + 2;
            let y0 = r.top + 1;
            unsafe {
                assert_ne!(SetViewportOrgEx(tile.dc, 1 - x0, 1 - y0, null_mut()), 0);
                assert!(IntersectClipRect(tile.dc, x0, y0, r.right, r.bottom) > 1);
            }
            round(tile.dc, r, fill, edge, diameter);
            unsafe {
                assert_ne!(SetViewportOrgEx(tile.dc, 0, 0, null_mut()), 0);
                SelectClipRgn(tile.dc, null_mut());
            }
            let mut shades = std::collections::HashSet::new();
            for y in 0..=diameter / 2 {
                assert_eq!(pixel(tile.dc, 0, y), background);
                for x in 0..=diameter / 2 {
                    let a = pixel(full.dc, r.left + x, r.top + y);
                    let right = r.right - 1 - x;
                    let bottom = r.bottom - 1 - y;
                    assert_eq!(a, pixel(full.dc, right, r.top + y));
                    assert_eq!(a, pixel(full.dc, r.left + x, bottom));
                    assert_eq!(a, pixel(full.dc, right, bottom));
                    assert_eq!(a, pixel(tile.dc, right - x0 + 1, bottom - y0 + 1));
                    if x >= 2 && y >= 1 {
                        assert_eq!(a, pixel(tile.dc, x - 1, y));
                    }
                    if ![fill, edge, background].contains(&a) {
                        shades.insert(a);
                    }
                }
            }
            assert!(
                shades.len() >= 5,
                "only {} intermediate shades at {dpi} dpi",
                shades.len()
            );
        }
    }
}

#[test]
fn translucent_edge_uses_the_capture_under_it_even_when_the_mask_is_reused() {
    let r = RECT {
        left: 5,
        top: 7,
        right: 83,
        bottom: 50,
    };
    let backdrops = [0x000000, 0xffffff, 0x105aaf];
    let corners = backdrops.map(|background| {
        let c = canvas();
        round(c.dc, r, background, background, 0);
        round(c.dc, r, 0xe29640, 0xe29640, 25);
        let mut samples = Vec::new();
        for y in 0..13 {
            for x in 0..13 {
                samples.push(unsafe { GetPixel(c.dc, r.left + x, r.top + y) });
            }
        }
        samples
    });
    let mut translucent = 0;
    for i in 0..corners[0].len() {
        let [black, white, color] = corners.each_ref().map(|v| v[i]);
        // The opaque part of the same foreground cancels, leaving the
        // contribution of the original pixel in each independent channel.
        let channel = |p: u32, shift: u32| ((p >> shift) & 255) as i32;
        let remaining = channel(white, 0) - channel(black, 0);
        if (1..255).contains(&remaining) {
            translucent += 1;
        }
        for shift in [0, 8, 16] {
            let delta = channel(color, shift) - channel(black, shift);
            let expected = (channel(backdrops[2], shift) * remaining + 127) / 255;
            assert!((delta - expected).abs() <= 2, "pixel {i}, channel {shift}");
        }
    }
    assert!(translucent >= 12);
}

// Optional visual proof from actual offscreen GDI pixels, with no desktop
// capture. Each 12 x 12 square is one unfiltered source pixel. Left is the
// old native primitive, right is the same panel using the production blend.
#[test]
#[cfg(feature = "ui-test-fixtures")]
fn magnified_toolbar_corner_pairs_share_their_geometry_and_colors() {
    const SIDE: i32 = 25;
    const TILE: i32 = SIDE * 12;
    const STEP: i32 = TILE + 12;
    const DIM: i32 = STEP + TILE;
    let theme = ToolbarTheme::new(Tones::resolve(false, 0x146bb8), 12, false);
    let fill = colorref(theme.tones.surface);
    let edge = colorref(theme.tones.divider);
    crate::surface::paint_sample("toolbar-corners", DIM, DIM, |dc| {
        let sample = canvas();
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 96,
            bottom: 80,
        };
        let bar = RECT {
            left: 4,
            top: 4,
            ..bounds
        };
        for (row, dpi) in [(0, 96), (1, 144)] {
            let diameter = px(2 * theme.radius, dpi);
            for col in 0..2 {
                round(sample.dc, bounds, 0x7c7c7c, 0x7c7c7c, 0);
                if col == 0 {
                    unsafe {
                        SetDCBrushColor(sample.dc, fill);
                        SetDCPenColor(sample.dc, edge);
                        assert_ne!(
                            RoundRect(
                                sample.dc, bar.left, bar.top, bar.right, bar.bottom, diameter,
                                diameter
                            ),
                            0
                        );
                    }
                } else {
                    round(sample.dc, bar, fill, edge, diameter);
                }
                unsafe {
                    assert_eq!(GetPixel(sample.dc, bar.left, bar.top), 0x7c7c7c);
                    assert_eq!(GetPixel(sample.dc, SIDE - 1, bar.top), edge);
                    assert_eq!(GetPixel(sample.dc, SIDE - 1, SIDE - 1), fill);
                    SetStretchBltMode(dc, COLORONCOLOR);
                    assert_ne!(
                        StretchBlt(
                            dc,
                            col * STEP,
                            row * STEP,
                            TILE,
                            TILE,
                            sample.dc,
                            0,
                            0,
                            SIDE,
                            SIDE,
                            SRCCOPY
                        ),
                        0
                    );
                }
            }
        }
    });
}

pub(super) fn canvas() -> Canvas {
    let screen = Area {
        x: 0,
        y: 0,
        w: 1366,
        h: 768,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(235)).unwrap();
    c.editing = true;
    c.selection = Area {
        x: 160,
        y: 40,
        w: 1020,
        h: 360,
    };
    c.editor.show_picker = true;
    c.editor.tool = Tool::Box;
    c
}

#[test]
fn properties_flip_and_only_visible_panels_own_the_mouse() {
    let mut c = canvas();
    for dpi in [96, 120, 144] {
        c.editor.strip_dpi = dpi;
        for compact in [false, true] {
            c.editor.toolbar_theme =
                ToolbarTheme::new(Tones::resolve(false, 0x155fb0), 13, compact);
            for above in [true, false] {
                c.selection.y = if above { 390 } else { 20 };
                let layout = c.strip();
                let main = layout.main;
                let props = layout.properties.unwrap();
                assert_eq!(props.y < main.y, above);
                assert!(props.w < main.w);
                assert!(((2 * main.x + main.w) - (2 * props.x + props.w)).abs() <= 2);
                assert_eq!(layout.captions.len(), if compact { 0 } else { 3 });
                assert_eq!(c.strip_panels(), [Some(main), Some(props)]);
                let y = props.y + props.h / 2;
                assert!(c.control_cursor((main.x + 4, y)).is_none());
                assert_eq!(c.control_cursor((props.x + 3, y)), Some(IDC_ARROW));
                let first = layout.items[0].2;
                assert!(
                    (first.bottom - first.top - px(c.editor.toolbar_theme.side, dpi)).abs() <= 1
                );
            }
        }
    }
}

#[test]
fn themed_buttons_use_rgb_without_tinting_the_stroke_or_export() {
    let mut c = canvas();
    let dest = canvas();
    let snapshot = |canvas: &Canvas| {
        dib::Packed::render(canvas)
            .unwrap()
            .inspect(|pixels| pixels.to_vec())
            .unwrap()
    };
    let source = snapshot(&c);
    let stroke = c.editor.annotation_color();
    for (dark, compact, dpi, accent) in [
        (false, false, 96, 0x155fb0),
        (true, true, 120, 0x7357bf),
        (true, false, 192, 0x007e80),
    ] {
        let t = Tones::resolve(dark, accent);
        c.editor.toolbar_theme = ToolbarTheme::new(t, 13, compact);
        c.editor.strip_dpi = dpi;
        c.editor.hover_tool = Some(Action::Save);
        let layout = c.strip();
        let at = |c: &Canvas, target| {
            let r = layout.items.iter().find(|item| item.0 == target).unwrap().2;
            let p = (r.left + px(3, dpi), (r.top + r.bottom) / 2);
            assert!(c.button(p) == Some(target));
            unsafe { GetPixel(dest.dc, p.0, p.1) }
        };
        c.toolbar(dest.dc);
        assert_eq!(at(&c, Action::Copy), colorref(t.primary));
        assert_eq!(at(&c, Action::Save), colorref(t.hover));
        assert_eq!(at(&c, Action::Pick(Tool::Box)), colorref(t.selected));
        assert_eq!(at(&c, Action::Undo), colorref(t.surface));
        c.editor.pressed = Some(Action::Save);
        c.toolbar(dest.dc);
        assert_eq!(at(&c, Action::Save), colorref(t.pressed));
        c.editor.pressed = None;
        assert_eq!(c.editor.annotation_color(), stroke);
        assert!(snapshot(&c) == source);
        c.editor.new_selection();
        assert_eq!(c.editor.toolbar_theme.tones.primary, accent);
        assert_eq!(c.editor.toolbar_theme.side, if compact { 30 } else { 34 });
    }
}

#[test]
fn simple_document_menu_distinguishes_preview_from_two_confirmed_sends() {
    let simple = document_actions(true);
    let full = document_actions(false);
    assert_eq!(simple.len(), 3);
    assert_eq!(full.len(), 2);
    assert!(simple[0].0 == Action::Document && simple[0].1.contains("预览"));
    for (idx, html) in [false, true].into_iter().enumerate() {
        assert!(full[idx].0 == Action::Convert(html));
        assert!(simple[idx + 1].0 == Action::Convert(html));
        assert!(simple[idx + 1].1.contains("确认后发送图片"));
        assert_eq!(full[idx].1, simple[idx + 1].1);
    }
}

#[test]
fn narrow_bar_keeps_a_usable_pin_before_disabled_redo_and_refreshes_hit_targets() {
    use crate::settings::pinned_tools::Extra;
    // At 30 DIP per button, 420 leaves room for one extra on the ten-item bar.
    let screen = Area {
        x: 0,
        y: 0,
        w: 420,
        h: 100,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(235)).unwrap();
    c.editing = true;
    c.selection = Area {
        x: 8,
        y: 8,
        w: 404,
        h: 24,
    };
    c.editor.tool = Tool::Select;
    c.editor.show_picker = true;
    c.editor.strip_dpi = 96;
    c.editor.toolbar_theme = ToolbarTheme::new(Tones::resolve(false, 0x155fb0), 13, true);
    c.editor.simple_toolbar = true;
    c.editor.pinned_tools = Slots::default()
        .replace(0, Some(Extra::Redo)).unwrap()
        .replace(1, Some(Extra::Table)).unwrap();

    let verify = |c: &Canvas, shown: Action, hidden: Action| {
        let layout = c.strip();
        let r = layout.items.iter().find(|v| v.0 == shown).expect("usable pin").2;
        assert!(c.button(((r.left + r.right) / 2, (r.top + r.bottom) / 2)) == Some(shown));
        assert!(layout.overflow.iter().any(|v| v.0 == hidden));
        assert!(!layout.overflow.iter().any(|v| v.0 == shown));
    };
    verify(&c, Action::Table, Action::Redo);
    c.editor.redo.push(Edit::Truncate(0));
    verify(&c, Action::Redo, Action::Table);
    c.editor.redo.clear();
    verify(&c, Action::Table, Action::Redo);
}

#[test]
fn two_positions_rebuild_hit_targets_without_changing_full_toolbar_or_selection() {
    use crate::settings::pinned_tools::Extra;
    let mut c = canvas();
    let pins = Slots::default().replace(0, Some(Extra::Table)).unwrap()
        .replace(1, Some(Extra::Mosaic)).unwrap();
    for dpi in [96, 120, 144, 168, 192] {
        c.editor.strip_dpi = dpi;
        c.editor.simple_toolbar = false;
        let full = c.strip();
        c.editor.pinned_tools = pins;
        assert!(Rc::ptr_eq(&full, &c.strip()));
        c.editor.simple_toolbar = true;
        let pinned = c.strip();
        for tool in [Action::Table, Action::Pick(Tool::Mosaic), Action::More] {
            let r = pinned.items.iter().find(|v| v.0 == tool).unwrap().2;
            assert!(c.button(((r.left + r.right) / 2, (r.top + r.bottom) / 2)) == Some(tool));
            assert!(!pinned.overflow.iter().any(|v| v.0 == tool));
        }
        c.editor.pinned_tools = Slots::default();
        let reset = c.strip();
        assert!(!Rc::ptr_eq(&pinned, &reset));
        assert!(reset.overflow.iter().any(|v| v.0 == Action::Table));
    }
    c.editor.pinned_tools = pins;
    c.editor.new_selection();
    assert_eq!(c.editor.pinned_tools, pins);
    let missing = Extra::CHOICES.iter().filter_map(|&(_, title)| {
        platform_win::locale::search_names(title).is_none().then_some(title)
    }).collect::<Vec<_>>();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn simple_layout_is_complete_unique_and_uses_the_visible_menu_anchor() {
    let mut c = canvas();
    let mut seen = 0;
    for (w, h) in [(320, 100), (320, 160), (480, 250), (720, 480), (1366, 768)] {
        c.screen = Area {
            x: -w,
            y: -100,
            w,
            h,
        };
        c.selection = Area {
            x: 20,
            y: 10,
            w: w - 30,
            h: h / 2,
        };
        for dpi in [96, 120, 144, 192] {
            c.editor.strip_dpi = dpi;
            for compact in [false, true] {
                c.editor.toolbar_theme =
                    ToolbarTheme::new(Tones::resolve(compact, 0x155fb0), 13, compact);
                for picker in [false, true] {
                    c.editor.show_picker = picker;
                    for tool in [
                        Tool::Select,
                        Tool::Box,
                        Tool::Arrow,
                        Tool::Text,
                        Tool::Highlight,
                        Tool::Pen,
                    ] {
                        c.editor.tool = tool;
                        c.editor.simple_toolbar = false;
                        let full = c.strip();
                        c.editor.simple_toolbar = true;
                        let layout = c.strip();
                        assert!(!Rc::ptr_eq(&full, &layout));
                        let available = |layout: &Strip, simple: bool| {
                            let mut items = Vec::new();
                            for a in layout
                                .items
                                .iter()
                                .map(|e| e.0)
                                .chain(layout.overflow.iter().map(|e| e.0))
                            {
                                if a == Action::ConvertMenu {
                                    items.extend(document_actions(simple).iter().map(|e| e.0));
                                } else if let Action::Options(kind) = a {
                                    items.extend(direct::options(kind, tool).iter().map(|e| e.0));
                                } else {
                                    items.push(a);
                                }
                            }
                            items
                        };
                        let mut normal = available(&full, false);
                        normal.push(Action::PinCopy);
                        if tool == Tool::Select {
                            normal.retain(|a| {
                                !matches!(
                                    a,
                                    Action::Pick(Tool::Select)
                                        | Action::Undo
                                        | Action::Redo
                                        | Action::Palette
                                        | Action::Width(_)
                                )
                            });
                        }
                        let simple = available(&layout, true);
                        assert!(!layout.overflow.iter().any(|e| e.0 == Action::Document));
                        assert!(layout.overflow.iter().any(|e| e.0 == Action::ConvertMenu));
                        assert_eq!(simple.len(), normal.len());
                        for action in normal {
                            assert_eq!(simple.iter().filter(|&&a| a == action).count(), 1);
                        }
                        assert!(layout.overflow.iter().any(|e| e.0 == Action::ReviewCopy));
                        assert!(full.overflow.iter().any(|e| e.0 == Action::ReviewCopy));
                        assert_eq!(simple.contains(&Action::Sample), picker);
                        let rect = |action| layout.items.iter().find(|e| e.0 == action).unwrap().2;
                        for action in [Action::More, Action::Copy, Action::Close] {
                            let r = rect(action);
                            assert!(
                                c.button(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
                                    == Some(action)
                            );
                        }
                        let anchor = c.style_anchor().unwrap();
                        let more = rect(Action::More);
                        assert_eq!((anchor.left, anchor.top), (more.left, more.top));
                        if w == 1366 {
                            let visible: Vec<_> = layout
                                .items
                                .iter()
                                .map(|e| e.0)
                                .take_while(|a| *a != Action::Pick(Tool::Select))
                                .collect();
                            let expected = direct::DRAWING
                                .iter()
                                .map(|v| v.0)
                                .chain([Action::Ocr, Action::More])
                                .chain(SIMPLE_OUTPUT);
                            assert!(visible.into_iter().eq(expected));
                        }
                        for (i, &(action, label, r)) in layout.items.iter().enumerate() {
                            assert!(
                                r.left >= 0 && r.right <= w && r.top >= 0 && r.bottom <= h,
                                "{label} {w}x{h}@{dpi}"
                            );
                            assert!(
                                c.button(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
                                    == Some(action),
                                "{label}"
                            );
                            for (_, _, other) in &layout.items[..i] {
                                assert!(
                                    r.left >= other.right
                                        || r.right <= other.left
                                        || r.top >= other.bottom
                                        || r.bottom <= other.top
                                );
                            }
                        }
                        let toggle = c.history_bounds()[0].unwrap();
                        assert!(
                            c.button((toggle.x + 1, toggle.y + 1)) == Some(Action::SkipHistory)
                        );
                        seen += 1;
                    }
                }
            }
        }
    }
    assert_eq!(seen, 480);
    c.editor.new_selection();
    assert!(c.editor.simple_toolbar);
}

#[test]
fn labels_keep_smooth_edges_and_match_when_repainted_in_a_clipped_tile() {
    let mut c = canvas();
    c.editor.strip_dpi = 144;
    c.editor.simple_toolbar = true;
    c.editor.hover_tool = Some(Action::Ocr);
    let full = canvas();
    for dark in [false, true] {
        c.editor.toolbar_theme = ToolbarTheme::new(Tones::resolve(dark, 0x155fb0), 11, false);
        c.toolbar(full.dc);
        let strip = c.strip();
        let rect = |a| strip.items.iter().find(|item| item.0 == a).unwrap().2;
        let mut copy = rect(Action::Copy);
        copy.left += px(33, 144);
        copy.right -= px(7, 144);
        let history = c.history_bounds()[0].unwrap();
        let toggle = RECT {
            left: history.x + px(25, 144),
            top: history.y + 5,
            right: history.x + history.w - px(7, 144),
            bottom: history.y + history.h - 5,
        };
        let mut tip = c
            .tip_bounds(strip.outer, rect(Action::Ocr), "本机识字")
            .unwrap();
        tip.left += px(10, 144);
        tip.right -= px(10, 144);
        for r in [copy, toggle, tip]
            .into_iter()
            .chain(strip.captions.iter().map(|v| v.1))
        {
            let mut shades = std::collections::HashSet::new();
            for y in r.top + 3..r.bottom - 3 {
                for x in r.left..r.right {
                    shades.insert(unsafe { GetPixel(full.dc, x, y) });
                }
            }
            assert!(
                shades.len() > 16,
                "only {} shades at {},{}",
                shades.len(),
                r.left,
                r.top
            );
        }

        // The editor redraws a damaged region with a translated viewport.
        // Start inside a glyph and check both sides of the clipping edge.
        let tile = canvas();
        let x = copy.left + 8;
        let y = copy.top + 5;
        unsafe {
            let saved = SaveDC(tile.dc);
            assert_ne!(saved, 0);
            assert_ne!(SetViewportOrgEx(tile.dc, 1 - x, 1 - y, null_mut()), 0);
            assert!(IntersectClipRect(tile.dc, x, y, copy.right, copy.bottom) > 1);
            c.toolbar(tile.dc);
            assert_ne!(RestoreDC(tile.dc, saved), 0);
            for row in y..copy.bottom {
                assert_eq!(GetPixel(tile.dc, 0, row - y + 1), 0xebebeb);
                for col in x..copy.right {
                    assert_eq!(
                        GetPixel(tile.dc, col - x + 1, row - y + 1),
                        GetPixel(full.dc, col, row)
                    );
                }
            }
        }
    }
}

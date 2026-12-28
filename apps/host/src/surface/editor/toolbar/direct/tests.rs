use super::super::tests::canvas;
use super::*;
use crate::settings::pinned_tools::Extra;
use platform_win::appearance::{Tones, ToolbarTheme};

fn center(s: &Strip, action: Action) -> Pt {
    let r = s
        .items
        .iter()
        .find(|v| v.0 == action)
        .expect("visible button")
        .2;
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn capture() -> Canvas {
    let mut c = canvas();
    c.editor.simple_toolbar = true;
    c.editor.tool = Tool::Select;
    c.editor.strip_dpi = 96;
    c.screen = Area {
        x: -1280,
        y: -720,
        w: 1280,
        h: 720,
    };
    c.selection = Area {
        x: 408,
        y: 266,
        w: 500,
        h: 364,
    };
    c
}

#[test]
fn critical_bottom_gap_keeps_the_main_row_above_and_copy_at_233() {
    let mut c = capture();
    let initial = c.strip();
    assert_eq!(
        initial.main,
        Area {
            x: 476,
            y: 210,
            w: 432,
            h: 46
        }
    );
    assert_eq!(initial.items.len(), 10);
    assert!(initial.properties.is_none());
    assert!(c.history_bounds()[0].unwrap().y >= 640);
    let copy = center(&initial, Action::Copy);
    assert_eq!(copy.1, 233);
    for tool in [Tool::Box, Tool::Arrow, Tool::Mask, Tool::Select, Tool::Text] {
        c.editor.tool = tool;
        assert_eq!(c.strip().main, initial.main);
        assert_eq!(center(&c.strip(), Action::Copy), copy);
        assert!(c.button(copy) == Some(Action::Copy));
        assert!(c.editor.activate_button(Action::Pick(tool)) == Action::Pick(Tool::Select));
    }
    assert!(c.editor.escape() && c.editor.tool == Tool::Select);
    assert!(!c.editor.escape());
}

#[test]
fn one_row_moves_pins_first_then_groups_drawing_without_changing_button_size() {
    let mut c = capture();
    for (width, expected, count) in [
        (1280, 432, 10),
        (452, 432, 10),
        (451, 314, 7),
        (390, 314, 7),
        (334, 314, 7),
        (320, 272, 7),
    ] {
        c.screen.w = width;
        c.selection = Area {
            x: 2,
            y: 10,
            w: 40,
            h: 32,
        };
        let s = c.strip();
        assert_eq!(s.main.w, expected);
        assert_eq!(s.items.len(), count);
        assert!(s.items.iter().all(|v| v.2.bottom - v.2.top == 34));
        assert!(s.items.iter().any(|v| v.0 == Action::Ocr));
    }
    c.editor.pinned_tools = Slots::default()
        .replace(0, Some(Extra::Pen))
        .unwrap()
        .replace(1, Some(Extra::Mosaic))
        .unwrap();
    for (width, expected) in [(524, 504), (523, 468), (487, 432), (452, 432)] {
        c.screen.w = width;
        assert_eq!(c.strip().main.w, expected);
    }
}

#[test]
fn active_object_controls_follow_content_and_undo_to_empty_keeps_redo() {
    let mut c = capture();
    let has = |c: &Canvas, a| c.strip().items.iter().any(|v| v.0 == a);
    for tool in [
        Tool::Box,
        Tool::Arrow,
        Tool::Text,
        Tool::Mask,
        Tool::Mosaic,
        Tool::Pen,
    ] {
        c.editor.tool = tool;
        assert!(has(&c, Action::Undo) && has(&c, Action::Redo));
        assert_eq!(
            has(&c, Action::Palette),
            !matches!(tool, Tool::Mask | Tool::Mosaic)
        );
        assert_eq!(has(&c, Action::Width(2)), tool != Tool::Mask);
    }
    c.editor.tool = Tool::Arrow;
    c.editor.begin((427, 288));
    assert!(c.editor.extend((486, 350), true));
    c.editor.pick(Tool::Select);
    assert!(has(&c, Action::Undo) && !has(&c, Action::Palette));
    c.editor.selected = Some(0);
    assert!(has(&c, Action::Palette) && has(&c, Action::Options(Ends)));
    c.editor.revise(false, &mut c.caption);
    assert!(has(&c, Action::Redo) && !c.editor.disabled(Action::Redo));
    assert!(!c.editor.marked());
    c.editor.revise(true, &mut c.caption);
    assert!(c.editor.marked());
}

#[test]
fn every_optional_pin_is_reachable_once_even_when_also_a_property() {
    let mut c = capture();
    for (pin, label) in Extra::CHOICES {
        c.editor.pinned_tools = Slots::default().replace(1, Some(pin)).unwrap();
        for w in [320, 390, 452, 488, 1366] {
            c.screen.w = w;
            for tool in [Tool::Select, Tool::Arrow, Tool::Mask, Tool::Mosaic] {
                c.editor.tool = tool;
                let layout = c.strip();
                let a = pins::action(pin);
                assert_eq!(
                    layout.items.iter().filter(|v| v.0 == a).count()
                        + layout.overflow.iter().filter(|v| v.0 == a).count(),
                    1,
                    "{w} {label}"
                );
            }
        }
    }
}

#[test]
fn outputs_and_metadata_stay_put_across_scales_edges_and_tools() {
    let mut c = capture();
    let mut checked = 0;
    for (w, h) in [
        (320, 100),
        (320, 160),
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
            for compact in [true, false] {
                c.editor.toolbar_theme =
                    ToolbarTheme::new(Tones::resolve(false, 0x155fb0), 13, compact);
                for (x, y, cw, ch) in [
                    (0, 0, w, h),
                    (9, 8, 32, 33),
                    (w - 50, h - 45, 40, 32),
                    (w / 3, h / 3, w / 3, h / 3),
                    (8, 3, w / 7, h - 6),
                ] {
                    c.selection = Area { x, y, w: cw, h: ch };
                    c.editor.tool = Tool::Select;
                    let first = c.strip();
                    let history = c.history_bounds()[0].unwrap();
                    for tool in [
                        Tool::Box,
                        Tool::Select,
                        Tool::Arrow,
                        Tool::Mask,
                        Tool::Pen,
                        Tool::Highlight,
                        Tool::Text,
                        Tool::Ellipse,
                        Tool::Mosaic,
                        Tool::Serial,
                        Tool::Lens,
                        Tool::Watermark,
                        Tool::Line,
                    ] {
                        c.editor.tool = tool;
                        let s = c.strip();
                        assert_eq!(first.main, s.main);
                        assert_eq!(c.history_bounds()[0].unwrap(), history);
                        for a in SIMPLE_OUTPUT {
                            assert_eq!(center(&first, a), center(&s, a));
                        }
                        for r in [Some(s.outer), s.info, s.properties].into_iter().flatten() {
                            assert!(
                                r.x >= 0 && r.y >= 0 && r.x + r.w <= w && r.y + r.h <= h,
                                "{w}×{h} {dpi} {r:?}"
                            );
                        }
                        assert!(
                            history.y + history.h <= s.outer.y
                                || history.y >= s.outer.y + s.outer.h,
                            "{w}×{h} {dpi} {history:?} {:?}",
                            s.outer
                        );
                        for &(a, title, r) in &s.items {
                            let p = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                            assert!(c.button(p) == Some(a), "{w}×{h} {dpi} {title}");
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 5850);
}

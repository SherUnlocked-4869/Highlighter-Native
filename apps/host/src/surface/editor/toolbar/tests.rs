use super::*;
use platform_win::appearance::{Tones, ToolbarTheme};

fn canvas() -> Canvas {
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

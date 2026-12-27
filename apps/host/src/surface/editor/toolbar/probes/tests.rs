use super::*;
use platform_win::appearance::{Tones, ToolbarTheme};

fn canvas(w: i32, h: i32, dpi: i32) -> Canvas {
    let screen = Area {
        x: -w,
        y: -180,
        w,
        h,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(238)).unwrap();
    c.editing = true;
    c.selection = Area {
        x: w / 12,
        y: h / 12,
        w: w * 5 / 6,
        h: h * 5 / 8,
    };
    c.editor.strip_dpi = dpi;
    c.editor.show_picker = true;
    c.editor.simple_toolbar = true;
    c.editor.tool = Tool::Box;
    c
}

fn inside(r: Area, p: Pt) -> bool {
    (r.x..r.x + r.w).contains(&p.0) && (r.y..r.y + r.h).contains(&p.1)
}

#[test]
fn readings_follow_the_sample_without_chasing_the_buttons() {
    for dpi in [96, 120, 144, 192] {
        let mut c = canvas(1920, 1080, dpi);
        for action in [Action::Sample, Action::Compare, Action::Measure] {
            c.switch_probe(action);
            assert!(c.strip().properties.is_none());
            let panel = c.probe_panel().unwrap();
            let bar = c.strip().outer;
            assert!(!overlaps(panel.area, bar));
            assert!(
                (panel.area.y + panel.area.h - bar.y).abs() <= px(6, dpi)
                    || (bar.y + bar.h - panel.area.y).abs() <= px(6, dpi)
            );
            for p in [
                (0, 0),
                (1919, 0),
                (1919, 1079),
                (0, 1079),
                (621, 400),
                (1320, 375),
            ] {
                let s = c.editor.sampling.as_mut().unwrap();
                s.current = Some((p, 0x0bcdff));
                let dock = c.probe_panel().unwrap();
                assert_eq!(dock.area, panel.area);
                let card = c.readout(Some(&dock)).unwrap();
                assert_eq!(
                    card.zoom,
                    action == Action::Measure,
                    "{dpi} dpi at {p:?}, bar {bar:?}, dock {:?}, card {:?}",
                    dock.area,
                    card.area
                );
                let r = card.area;
                assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= c.screen.w && r.y + r.h <= c.screen.h);
                assert!(!inside(r, p) && !overlaps(r, dock.area) && !overlaps(r, bar));
                let gap = px(19, dpi);
                assert!((r.x - gap..=r.x + r.w + gap).contains(&p.0));
                assert!(
                    (r.y - gap..=r.y + r.h + gap).contains(&p.1),
                    "{dpi} at {p:?} {r:?} {bar:?}"
                );
                assert!(c.control_cursor((r.x + r.w / 2, r.y + r.h / 2)).is_none());
            }
            c.editor.sampling.as_mut().unwrap().current = Some(((960, 355), 0));
            let normal = c.readout(Some(&panel)).unwrap();
            c.editor.sampling.as_mut().unwrap().flip = true;
            let flipped = c.readout(c.probe_panel().as_ref()).unwrap();
            assert!(!overlaps(normal.area, flipped.area));
            c.editor.hide_tools = true;
            assert!(c.probe_panel().is_none() && c.readout(None).is_none());
            c.editor.hide_tools = false;
            assert!(c.editor.escape());
            assert!(c.strip().properties.is_some());
        }
    }
}

#[test]
fn readings_stay_clear_of_buttons_across_the_bitmap() {
    for (w, h, dpi) in [
        (640, 480, 96),
        (1280, 720, 192),
        (1366, 768, 120),
        (1080, 1920, 144),
        (3840, 2160, 144),
    ] {
        let mut c = canvas(w, h, dpi);
        for (simple, private) in [(true, false), (true, true), (false, false), (false, true)] {
            c.editor.simple_toolbar = simple;
            c.editor.skip_history = private;
            for action in [Action::Sample, Action::Compare, Action::Measure] {
                c.switch_probe(action);
                let dock = c.probe_panel().unwrap();
                let bar = c.strip().outer;
                let [toggle, hint] = c.history_bounds();
                let obstacles = [Some(bar), Some(dock.area), toggle, hint];
                let positions = |edge: i32| (0..=12).map(move |i| i * (edge - 1) / 12);
                for x in positions(w) {
                    for y in positions(h).chain([
                        bar.y - 1,
                        bar.y + bar.h,
                        dock.area.y - 1,
                        dock.area.y + dock.area.h,
                    ]) {
                        let p = (x, y);
                        if !(0..h).contains(&y)
                            || obstacles.into_iter().flatten().any(|r| inside(r, p))
                        {
                            continue;
                        }
                        let s = c.editor.sampling.as_mut().unwrap();
                        let a = ((x + w / 2) % w, (y + h / 2) % h);
                        s.first = (action != Action::Sample).then_some((a, 0));
                        s.current = Some((p, 0xffffff));
                        let r = c.readout(Some(&dock)).unwrap().area;
                        assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= w && r.y + r.h <= h);
                        assert!(!inside(r, p));
                        assert!(
                            !obstacles.into_iter().flatten().any(|o| overlaps(o, r)),
                            "{w}x{h} at {dpi} dpi, {p:?}, {r:?}, {obstacles:?}"
                        );
                    }
                }
                assert!(c.editor.escape());
            }
        }
    }
}

#[test]
fn avoid_both_endpoints_and_the_measurement_segment() {
    let mut c = canvas(1366, 768, 120);
    c.switch_probe(Action::Measure);
    for (a, b) in [
        ((1060, 450), (616, 250)),
        ((2, 2), (1330, 470)),
        ((1030, 180), (1300, 475)),
    ] {
        let s = c.editor.sampling.as_mut().unwrap();
        s.first = Some((a, 0));
        s.current = Some((b, 0));
        s.locked = true;
        let r = c.readout(c.probe_panel().as_ref()).unwrap().area;
        assert!(
            !inside(r, a) && !inside(r, b) && !layout::crosses(r, a, b),
            "{a:?} {b:?} {r:?}"
        );
    }
    let mut damage = Vec::new();
    line_damage((3840, 2160), (0, 0), |r| damage.push(r));
    assert!(damage.len() < 40 && damage.iter().all(|r| r.right - r.left <= 133));
    for x in 0..=3840 {
        let y = x * 2160 / 3840;
        assert!(
            damage
                .iter()
                .any(|r| r.left <= x && x < r.right && r.top <= y && y < r.bottom)
        );
    }
}

#[test]
fn native_probe_samples_keep_colorref_pixels_and_use_the_current_theme() {
    for (name, action, dark, locked) in [
        ("picker", Action::Sample, false, false),
        ("contrast", Action::Compare, true, true),
        ("ruler", Action::Measure, false, false),
        ("ruler-locked", Action::Measure, true, true),
    ] {
        let mut c = canvas(956, 512, 96);
        c.editor.toolbar_theme = ToolbarTheme::new(Tones::resolve(dark, 0x006baf), 10, false);
        let a = (300, 134);
        let b = (492, 214);
        let white = colorref(0xffffff);
        let blue = colorref(0x146baf);
        round(c.dc, rect(c.selection), white, white, 0);
        for y in [112, 150, 188, 226] {
            round(
                c.dc,
                RECT {
                    left: 164,
                    top: y,
                    right: 380,
                    bottom: y + 14,
                },
                colorref(0xe1eaf3),
                colorref(0xe1eaf3),
                12,
            );
        }
        round(
            c.dc,
            RECT {
                left: 418,
                top: 112,
                right: 660,
                bottom: 217,
            },
            blue,
            blue,
            16,
        );
        c.switch_probe(action);
        let s = c.editor.sampling.as_mut().unwrap();
        if action != Action::Sample {
            s.first = Some((a, white));
        }
        s.current = Some((b, blue));
        s.locked = locked;
        let panel = c.probe_panel().unwrap();
        let card = c.readout(Some(&panel)).unwrap();
        crate::surface::paint_sample(name, c.screen.w, c.screen.h, |dc| {
            assert!(c.draw(dc, false));
            c.toolbar(dc);
            let r = card.area;
            let t = c.editor.toolbar_theme.tones;
            assert_eq!(
                unsafe { GetPixel(dc, r.x + r.w / 2, r.y + 4) },
                colorref(t.surface)
            );
            if action == Action::Sample {
                assert_eq!(unsafe { GetPixel(dc, r.x + 24, r.y + 24) }, blue);
            }
            if action == Action::Compare {
                assert_eq!(unsafe { GetPixel(dc, r.x + 149, r.y + 20) }, blue);
            }
        });
    }
}

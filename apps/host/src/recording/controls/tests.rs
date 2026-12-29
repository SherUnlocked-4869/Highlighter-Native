//! Painted examples use a synthetic status and memory DC. Do not call
//! open(), reveal(), session commands, storage probes or capture APIs here.
use super::*;

fn sample(phase: u8, mode: &str) -> Hud {
    Hud {
        bar: null_mut(),
        edges: vec![],
        bounds: RECT::default(),
        follow: null_mut(),
        last_frame: None,
        thickness: 2,
        target: "30 FPS  ·  1280 × 720".to_owned(),
        mic: true,
        system: true,
        more: mode == "more",
        drawing: mode == "tools",
        style: ink::Style::default(),
        ink_error: false,
        status: Status {
            phase,
            elapsed_secs: 3629,
            error_code: if phase == PHASE_ERROR {
                ERROR_CAPTURE
            } else {
                0
            },
            audio_tracks: AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC,
            countdown_secs: 3,
            ..Default::default()
        },
        space: space::View::Remaining(space::Limit::Output, 1360),
        markers: Default::default(),
        confirm: mode == "confirm",
        pressed: None,
        hover: None,
        theme: ToolbarTheme::default(),
        buffer: PanelBuffer::default(),
        expires: None,
    }
}

fn area(dpi: i32) -> RECT {
    let width = (WIDTH * dpi + 48) / 96;
    RECT {
        right: width,
        bottom: width * HEIGHT / WIDTH,
        ..Default::default()
    }
}

#[test]
#[cfg(feature = "ui-test-fixtures")]
fn recording_control_samples() {
    use platform_win::locale::{Language::*, with_test_language};
    for (language, phase, mode, dpi) in [
        (Simplified, PHASE_RECORDING, "regular", 96),
        (English, PHASE_RECORDING, "more", 120),
        (Simplified, PHASE_PAUSED, "tools", 144),
        (English, PHASE_RECORDING, "confirm", 96),
        (English, PHASE_ERROR, "error", 96),
        (Traditional, PHASE_STARTING, "starting", 120),
    ] {
        with_test_language(language, || {
            let r = area(dpi);
            let mut hud = sample(phase, mode);
            let tones = if mode == "starting" {
                platform_win::appearance::Tones::sample_contrast(true)
            } else {
                platform_win::appearance::Tones::resolve(matches!(mode, "more" | "tools"), 0x155fb0)
            };
            hud.theme = ToolbarTheme::new(tones, 12, false);
            crate::surface::paint_sample(&format!("recording-{mode}"), r.right, r.bottom, |dc| {
                hud.buffer.paint(dc, r, r, |dc| hud.draw(dc, r))
            });
        });
    }
}

#[test]
fn recording_bar_hover_damage_matches_complete_frames_and_stationary_pointer_is_idle() {
    for dpi in [96, 120, 144, 192] {
        for mode in ["regular", "more", "tools", "confirm"] {
            let r = area(dpi);
            let mut hud = sample(PHASE_RECORDING, mode);
            let actions = hud.buttons(r.right, r.bottom);
            let image = || {
                unsafe { platform_win::MemoryBitmap::dib32(null_mut(), r.right, r.bottom) }.unwrap()
            };
            let (frame, bits) = image();
            let (reference, other) = image();
            let len = (r.right * r.bottom) as usize;
            hud.buffer.paint(frame.dc(), r, r, |dc| hud.draw(dc, r));
            let mut previous = None;
            for next in actions.iter().map(|v| Some(v.0)).chain([None]) {
                let (enter, damage) = hud.hover_change(r, next).unwrap();
                assert_eq!(enter, previous.is_none());
                assert_eq!(damage[0].is_some(), previous.is_some());
                assert_eq!(damage[1].is_some(), next.is_some());
                assert!(hud.hover_change(r, next).is_none());
                for d in damage.into_iter().flatten() {
                    assert!(d.right - d.left < r.right / 3);
                    hud.buffer.paint(frame.dc(), r, d, |dc| hud.draw(dc, r));
                }
                hud.buffer.paint(reference.dc(), r, r, |dc| hud.draw(dc, r));
                unsafe {
                    assert_ne!(GdiFlush(), 0);
                    let a = std::slice::from_raw_parts(bits, len);
                    let b = std::slice::from_raw_parts(other, len);
                    assert!(
                        a == b,
                        "{mode} at {dpi}, first mismatch {:?}",
                        a.iter().zip(b).position(|(x, y)| x != y)
                    );
                }
                previous = next;
            }
        }
    }
}

#[cfg(feature = "ui-test-fixtures")]
#[test]
fn every_recording_command_fits_and_hits_the_same_rect_across_languages() {
    use platform_win::locale::{Language, with_test_language};
    let (frame, _) = unsafe { platform_win::MemoryBitmap::dib32(null_mut(), 1, 1) }.unwrap();
    for lang in Language::ALL {
        with_test_language(lang, || {
            for dpi in [96, 120, 144, 168, 192, 240, 288, 384, 480] {
                let area = area(dpi);
                let px = |n: i32| (n * area.right + WIDTH / 2) / WIDTH;
                let body = crate::surface::UiText::new(frame.dc(), px(13));
                for (phase, mode) in [
                    (PHASE_STARTING, "starting"),
                    (PHASE_RECORDING, "regular"),
                    (PHASE_PAUSED, "regular"),
                    (PHASE_RECORDING, "more"),
                    (PHASE_RECORDING, "tools"),
                    (PHASE_RECORDING, "confirm"),
                    (PHASE_STOPPING, "stopping"),
                    (PHASE_ERROR, "error"),
                    (PHASE_CANCELLED, "cancel"),
                ] {
                    let h = sample(phase, mode);
                    let buttons = h.buttons(area.right, area.bottom);
                    let mut bound = area.right;
                    for (a, label, r) in buttons {
                        assert!(r.right < bound && r.top > 0 && r.bottom < area.bottom);
                        for (x, y) in [(r.left, r.top), (r.right - 1, r.bottom - 1)] {
                            assert!(h.target_at(area, POINT { x, y }) == Some(a));
                        }
                        assert!(
                            h.target_at(
                                area,
                                POINT {
                                    x: r.right,
                                    y: r.top
                                }
                            )
                            .is_none()
                        );
                        assert!(
                            h.target_at(
                                area,
                                POINT {
                                    x: r.left,
                                    y: r.bottom
                                }
                            )
                            .is_none()
                        );
                        bound = r.left;
                        if matches!(
                            a,
                            Action::Tool(_) | Action::More | Action::Color | Action::Pointer
                        ) {
                            continue;
                        }
                        let alternatives: &[&str] = match a {
                            Action::System => {
                                &["恢复应用声", "恢复系统声", "应用声静音", "系统声静音"]
                            }
                            Action::Mic => &["解除静音", "麦克风静音"],
                            Action::Highlight => &["鼠标高亮", "关闭高亮"],
                            _ => &[label],
                        };
                        for &value in alternatives {
                            let name = tr(value);
                            let gap = r.right - r.left - body.measure(&wide(name)).unwrap().cx;
                            assert!(
                                gap >= px(4),
                                "{lang:?} {dpi} {mode} {name}: remaining width {gap}"
                            );
                        }
                    }
                    if matches!(phase, PHASE_PAUSED | PHASE_RECORDING) && mode != "confirm" {
                        let timer = crate::surface::UiText::new(
                            frame.dc(),
                            px(if h.more { 16 } else { 18 }),
                        )
                        .heading();
                        let available = if mode == "regular" && phase == PHASE_RECORDING {
                            px(125)
                        } else {
                            bound - px(8)
                        };
                        assert!(
                            timer.measure(&wide("01:00:29")).unwrap().cx <= available - px(33),
                            "{lang:?} {dpi} {mode}"
                        );
                    }
                }
            }
        })
    }
}
